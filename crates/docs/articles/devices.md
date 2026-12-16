Zeron can run your chats on more than one machine. Each project belongs to one device and its chats run there, while you follow them from the Zeron window in front of you.

## Connect your devices

Out of the box Zeron uses a local workspace on this device only. To see your other machines, open [Settings > Account](zeron://settings/account) and click **Enable sync**. Your browser opens to sign in, and an **Enable sync** dialog waits for you; **Open browser again** reopens the page, and **Cancel** drops the half-finished sign-in and keeps you in the local workspace.

If your account has no workspace yet, Zeron asks you to **Create your workspace**: type a name and click **Create**. If you already belong to workspaces, pick one under **Or continue in a workspace you belong to**.

Once you are signed in, a **Sync is ready** dialog offers the switch:

- **Bring my work** moves this device's sessions and projects into the synced workspace.
- **Start fresh** opens the synced workspace without them. They stay on this device.
- **Switch now** appears instead of those two when this device has nothing to bring.
- **Later** closes the dialog. Click **Finish sync setup** in Settings > Account to come back to it.

Zeron switches in place, without a restart. With **Bring my work**, **Bringing your work over** shows each session as it is copied, then **You're all set** says how many moved; click **Continue**. If the copy stops, **Import didn't finish** keeps what was already copied: **Retry import** copies only what is missing, and **Later** leaves it for **Finish sync setup** in Settings > Account.

If the switch cannot finish in place, **Sync needs a restart** asks you to quit and reopen Zeron (**Quit Zeron**). When the app is connected to a background service, the button reads **Stop daemon and quit**. Sessions that stayed local remain on this device and are not uploaded.

Sign in the same way on each machine you want to connect. On a server without a window, use `zeron login`; see [Command line and servers](zeron://docs/command-line). On your phone, see [Zeron on iPhone](zeron://docs/mobile).

### Signing out

With sync on, Settings > Account shows **Sign out**. **Sign out?** explains that Zeron removes your credentials, closes the synced workspace, and continues in local mode. Click **Sign out** to confirm.

### Connection status

When Zeron cannot reach the sync server for a while, or changes are waiting to upload, a caption appears at the bottom of the sidebar:

| Caption | Meaning |
| --- | --- |
| **Reconnecting…** | Zeron is trying to reach the server again. |
| **Offline — sends are saved** | This device is offline. What you send goes out when it reconnects. |
| **Sync queued — changes are saved** | Changes in the open chat are waiting to upload. |
| **Syncing…** | The open chat is catching up. |
| **Offline — changes are saved** | The open chat's connection is down; its changes are kept. |
| **Changes could not be saved** | Zeron could not write the open chat's changes to disk. |

To dig deeper, `zeron sync` in a terminal shows the live sync state.

## Settings > Devices & updates > Devices

[Settings > Devices & updates > Devices](zeron://settings/devices) lists the machines in your workspace:

- **This device** is the machine you are using.
- **Other devices** shows the rest, with their platform, Zeron version, and **Online** or when they were last seen. A local workspace has no **Other devices** list.

![Settings > Devices & updates > Devices](devices-settings.jpg)

The right side of each row says whether the device **accepts work** or **does not accept work**, how many projects it keeps, and, while chats are working there, how many, such as **2 chats running**. The **…** menu has **Rename**, and **Remove…** for a device other than this one that is not online; a new name applies across the workspace. Click a row to open that device's page; **Devices** at the top goes back to the list.

A new device takes its name from the computer's name or hostname. To pick the name a server registers with, set `ZERON_DEVICE_NAME` before it first starts; a name you set with **Rename** is kept after that. Phones show up with the platform **iOS**.

### A device's page

The page shows what the device can do for the others:

- **Toolchains**: the build tools found there with their versions, such as rustc, node, docker or xcode.
- **Agents**: the agents installed there. One that is installed but not signed in reads **(signed out)**; a chat sent to that device with that agent is refused until you sign in on it.
- **Accept work from your other devices**: while on, chats and Bots on your other devices can run on this one. Turn it off and the device refuses work sent to it, chats moved to it, and commands from your other devices. The switch works only on the device itself; on another device's page it is shown with **Change it on** and the device's name. It is on by default.
- **Projects on this device**: each project with its folder. A project you added there reads **lives here**. A project Zeron cloned there for work sent from another device shows its size and, on that device's own page, **Forget**: Zeron asks first, then removes the project from that device and deletes the clone with its build output. The project stays on your other devices. A project with a chat working in it is not forgotten until the chat stops.

A device that is offline, or that runs a Zeron too old to answer, shows what its row knows and a line saying the rest cannot be read now.

## Run a chat on another device

- **New project**: with more than one device, the add-project picker first asks for a device (**Search devices…**), then a location and a folder on it. A dot shows whether each device is online. The project stays tied to that device.
- **New chat**: pick the device in the new chat's project menu, under **Work in**. See the next section for what goes along.
- **A chat you already started**: right-click it in the sidebar and choose **Continue on another device…** to carry on in a new chat on another machine, with its branch and uncommitted changes. See [Hand off a thread](zeron://docs/handoff).
- **From an agent**: an agent can start a child, or run one command, on another device with this chat's code. See [Delegation and subagents](zeron://docs/delegation).

A chat that runs on another device wears that device's mark, in a color of its own for each device (violet for Cloud), never this device's: as a badge on the corner of its project in the sidebar, after its title in its tab, and beside it in the @ menu. With **Organize** set to **By device**, each group's header reads **· this device** or **· offline**. A delegation row for work on another device shows a ring and a running clock while it works, a tick when it is done, and **Lost connection** when the device goes offline. In such a chat the line under the composer starts with the device, hovering it shows **Device**, **Folder** and **Branch**, and the empty composer reads **Message** and the device's name.

## Send a new chat to another device with your code

With a git project of this device chosen in a new chat, the device list under **Work in** says what each other device would need:

| Row | Meaning |
| --- | --- |
| **has** and the project | The device has the same repository. Your work is sent on top of it. |
| **clones** the project **first** | The device does not have it. It clones the project on this first run and keeps it. |
| **not accepting work** | Its owner switched **Accept work from your other devices** off there. The row cannot be picked. |
| **update Zeron there** | Its Zeron is too old to take your code. Picking it shows that device's own projects, as before. |
| **Offline** | The device cannot be reached and cannot be picked. |

Rest the pointer on a device to see its system, its toolchains, and which agents are signed in or signed out there. The line under the list reads **Your branch and unsaved changes go with the chat.**

Pick a device and the project stays chosen. The branch list then starts with this device's branch, marked **This device**: with it chosen, a line under the composer says the branch and its unsaved changes go to that device and that the work comes back as a branch. Under **On** and the device's name are that device's own branches; pick one of those and the chat runs on that device's copy, and nothing is sent.

When you send the first message, Zeron first sends the folder: its branch, the commits you have not pushed, your uncommitted changes and new files git does not ignore. The composer reads **Sending** the branch **to** the device and keeps your message until the code has landed; a first-run clone can take a few minutes. If the device refuses, because the agent is not installed or not signed in there, or it stopped accepting work, the reason shows over the composer, your message stays, and no chat is made. Then the chat starts on that device in the folder the code landed in. Nothing in this device's folder changes.

To get the result, right-click the chat in the sidebar on the device that sent it and choose **Bring work back**. Zeron writes the chat's work there, commits and uncommitted changes, to a branch named `zeron/<device>/<branch>` in this device's repository and says so: the branch is not merged and not checked out. Bring it back again later and the same branch moves forward. Archiving the chat brings its work back once more and gives the folder on the other device back.

The next new chat starts on this device again: a device has to be picked each time code is sent.

## What stays on this device

Some features work against the machine in front of you:

- Device tabs (simulators and emulators) need the chat to run on this computer.
- A browser tab in a remote chat opens localhost on this device. To reach a dev server on the other machine, open the preview Zeron detects for it from a new tab.
- Voice mode uses this device's microphone and speaker, and streams the audio straight to Codex's voice service, not through the device that runs Codex. **Codex voice device** in [Settings > This Mac > Voice](zeron://settings/voice) chooses which device runs Codex for the call.

> A device shows as **Online** when it has checked in within roughly the last minute; a running Zeron checks in every 15 seconds.
