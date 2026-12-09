Zeron updates itself and the agent CLIs it runs, and tells you what changed in each release.

## Updating the app

Zeron checks for a new version shortly after launch and then every hour. When one is out, a round download button appears in the app rail, just above **Settings**. Hover it to read its status:

- **Update available**: click to download in the background.
- **Downloading**: keep working while it downloads. An arrow drops into a tray under a turning arc.
- **Update ready — restart to apply**: click to restart into the new version. The button pops, shows a check, and turns into a restart arrow with a pulsing halo.
- **Update failed**: click to try again.
- **Restarting…**: Zeron is quitting to start the new version.

Zeron downloads only when you click, and a downloaded update installs only when you restart from the button or the update dialog; quitting Zeron does not install it. Turn on **Automatic updates** in [Settings > Devices & updates > Updates](zeron://settings/updates) to have it download on its own and install when you quit. Setting `ZERON_AUTO_UPDATE` wins over the switch while it is set; see [Command line and servers](zeron://docs/command-line).

Some copies of Zeron cannot replace themselves, and the button says so:

- **Update available — v… · download from GitHub**: a copy no installer set up, such as a source build. Clicking opens the releases page and hides the button until the next version.
- **Update available — v… · run `zeron update`**: install it from a terminal (see [Command line and servers](zeron://docs/command-line)). Clicking hides the button until the next version.
- A copy without permission to replace itself, or a Mac copy running from a disk image or another temporary location, shows **Update available**, and clicking explains why. On a Mac, move Zeron to your Applications folder and reopen it.

## Settings > Devices & updates > Updates

[Settings > Devices & updates > Updates](zeron://settings/updates) gathers every update in one page:

- **This Mac**: **Version** shows the version you run and the same steps as the rail button: **Check for Updates**, **Checking…**, **Download**, **Downloading…**, **Restart to update**, or **Retry** when a check or download failed. **Automatic updates** downloads in the background and installs when Zeron quits.
- **Agent CLIs**: each agent CLI installed on this Mac with its version and the new one, its **Update policy** (**Notify**, **Auto when idle**, or **Off**) and **Update**. **Update all** updates every agent that has one.
- **Devices**: each paired device with the Zeron version it runs. Update another device on that device.

**Update everything** in the page header opens a dialog that lists this Mac with what will update: Zeron itself, which restarts last, and its agent CLIs, with how many running threads will be interrupted. Other devices are listed under **skipped** with "update on that device". Click **Update** to start, or **Cancel**.

![The Updates page in Settings > Devices & updates](updates-page.jpg)

To check by hand, choose **Zeron > Check for Updates…** in the menu bar on macOS, or **Check for Updates** in [Settings > Devices & updates > Updates](zeron://settings/updates) on Windows and Linux. The dialog tells you whether **Zeron is up to date**, or offers **Download** and then **Restart to update**. **Later** closes it without restarting.

From a terminal, `zeron update` checks and installs in one step, and `zeron update --check` only reports.

## Updating agents

When agent CLIs (Claude, Codex, and others) have an update on any of your devices, the **Help** menu in the app rail shows **Agent updates** with how many; click it to open [Settings > Devices & updates > Updates](zeron://settings/updates), where each agent has **Update** and **Update all** updates every agent that has one. On a new install, setup's **Your agents** step shows the same count with **Update all**.

[Settings > Devices & updates > Updates](zeron://settings/updates) sets each agent's **Update policy**: **Notify**, **Auto when idle**, or **Off**. The refresh button in the header of [Settings > Providers](zeron://settings/providers) looks for new versions. With **Check for agent and plugin updates** off in [Settings > General](zeron://settings/general) under **Privacy**, Zeron looks only when you check yourself.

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
- **Agent updates**, when an agent CLI has an update: how many, and a click opens [Settings > Devices & updates > Updates](zeron://settings/updates).

## One sheet per launch

Zeron shows at most one sheet each time it starts. A new install opens on setup in three steps: a welcome that offers sync (**Use without an account** keeps everything on this device), **Your agents**, and a last step with a link to these docs. After an update it is the What's new card above, and only one card is shown however many releases you skipped. How Tasks and plans work is in [Tasks](zeron://docs/tasks) and [Mission](zeron://docs/mission).

## What Zeron sends on its own

**What Zeron sends on its own**, under **Privacy** in [Settings > General](zeron://settings/general), lists four kinds of request Zeron and its agents make without you asking. Each is on until you turn it off, and the row says how many are on, such as **4 of 4 on**. Click the row to show its switches.

- **Check agent usage automatically** asks each signed-in agent's provider for your plan usage at start, every 5 minutes and after turns. Off, it asks only when you open the account picker.
- **Check for agent and plugin updates** looks for new agent versions every 6 hours, and for plugin updates. Off, it looks only when you check yourself. Zeron's own updates are not affected.
- **Download model lists and prices** fetches model lists, prices from models.dev, and which agent versions Zeron works with. Off, Zeron uses the copies it has and cannot warn about an agent version it does not support.
- **Let agents send their own telemetry**: off, every agent Zeron starts gets its telemetry and error reports turned off. Claude Code and Codex honor this; another agent may still send its own. It applies as each agent starts.

**Send crash and error reports** is its own row below it, on until you turn it off. It sends Zeron's server a scrubbed report when Zeron or its engine crashes or hits an error, including macOS's crash logs for this Zeron, whether or not you're signed in. When you're signed in, a report is linked to your Zeron account. Off, nothing is kept to send later, and reports waiting to go are deleted. With the `ZERON_DISABLE_ERROR_REPORTING` environment variable set, the row reads **Disabled by ZERON_DISABLE_ERROR_REPORTING.** and its switch is off and can't be changed.
