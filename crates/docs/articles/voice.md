Dictation turns your speech into text in the composer, using a speech model that runs on this device. Voice mode is a live spoken conversation with a Codex agent.

## Turn on dictation

Open [Settings > This Mac > Voice](zeron://settings/voice) and switch on **Dictation**. The first time, Zeron downloads a speech model, **Parakeet Ultra** unless you picked another; its row under **Speech models** shows the size, then the download progress with **Cancel**. Dictation turns on when the download finishes.

The same card has:

- **Microphone**, shown once dictation is on and the model is downloaded: **System default** or a specific input. If the microphone you chose is unplugged, it shows as **Disconnected microphone** and Zeron records from the system default until it comes back.
- **Shortcut**, always shown: hold to talk, release to transcribe. The default is Cmd+D. You can rebind it before the model is downloaded.

Turning **Dictation** off while the download it started runs cancels that download; **Cancel** on the model's row does too.

Each model's row has **Remove** while any of its files are on disk, and **Download** picks a stopped download up where it left off. Removing the model in use switches to another downloaded model, or turns dictation off when there is none. Switching **Dictation** off keeps the models on disk.

The **Speech models** list has a row per model with its size and how many languages it knows. **Download** gets a model and puts it in use, **Use** switches to one you have, and **In use** marks the one dictation uses. **Cohere Transcribe** is the second model; it picks the language of each recording among your system's languages that it knows. On Linux and Windows its row says **Slower on this computer**. On a computer whose processor lacks AVX2, the list says speech models can't run there.

Under the list, **Keep the model ready** sets how long the model stays in memory after you dictate: **Instant**, **15 seconds**, **1 minute**, **5 minutes** (the default), **15 minutes**, **1 hour** or **Always**. The row says how much memory the model holds. A released model loads again as you start speaking.

## Dictate into the composer

With dictation on, a microphone button appears in the composer. Hold the button or hold Cmd+D, wait for **Listening**, speak, then release. The composer shows **Transcribing…** while your audio is processed on this device, and the text lands in your draft. One recording can be up to one minute long. Keep holding while you speak; a tap only shows a reminder.

The composer tells you where dictation is:

| Status | Meaning |
| --- | --- |
| **Starting…** | The microphone is starting, or the last dictation is still finishing. Wait for **Listening** before you speak. |
| **Listening** | Speak now; release when you are done. |
| **Transcribing…** | Your audio is being turned into text on this device. |
| **No speech recognized. Your draft is unchanged.** | Nothing was heard. Check your microphone, then try again. |
| **Hold to dictate** | You tapped instead of holding. Keep holding the microphone or the shortcut while you speak. |
| **Still transcribing** | Transcribing is taking longer than usual. The words land in your draft when they are ready; Escape stops it. |
| **Dictation stopped** | Something went wrong; the reason is shown under it. Click **Dismiss** to clear it. |

The first time, macOS asks for microphone access; the press waits for your answer, and recording starts if you allow it while still holding. A press while the last dictation is finishing waits, then starts. If you type while you dictate, the words land at the caret as the draft stands, as one undo step. Words that arrive while an input method is composing wait until it ends.

To throw a recording away, click the **×** that replaces the attach button while you dictate (**Cancel dictation**), or press Escape.

## Voice mode

Voice mode needs Codex installed on this device and turned on in [Settings > Providers](zeron://settings/providers). When it is available, a microphone button sits in the lower part of the left rail (tooltip **Start voice · Codex orchestrator**). Click it to start a call. A full-window voice stage opens with the call timer and these controls:

- **Mute** (or press M)
- **Transcript** opens the voice session's chat. It shows a dot when Codex is asking you something.
- **End** hangs up.
- **Back to chats** (or press Escape) hides the stage. The call keeps running.

While a call is live, the rail button turns into an animated orb. Click it to bring the stage back.

## Voice settings

- **Codex voice device** picks which of your devices runs Codex for the call. The audio goes from this device straight to Codex's voice service, not through the device you pick. You cannot change it during a call.
- **Codex voice style** picks the voice, or **Codex default**. The list offers **Juniper**, **Maple**, **Spruce**, **Ember**, **Vale**, **Breeze**, **Arbor**, **Sol**, and **Cove**; when a call reports its own list of voices, the menu shows that list instead. A change applies to your next voice session.

A call plays a short chime when it starts and when it ends. You can also call Codex from your phone; see [Zeron on iPhone](zeron://docs/mobile).

> If a call cannot start, the rail button shows a small warning dot and a card explaining why, such as signing in to Codex with ChatGPT.
