# User guide

AlbertOS is a touchscreen you talk to. It answers with a language model you choose, and controls your home through modules.

- [App or full system](#app-or-full-system)
- [What you need](#what-you-need)
- [Install](#install)
- [First start](#first-start)
- [Set up the assistant, voice and modules](#set-up-the-assistant-voice-and-modules)
- [Everyday use](#everyday-use)
- [Update](#update)
- [Your data](#your-data)
- [Troubleshooting](#troubleshooting)

## App or full system

AlbertOS can be used in two ways and works out which one by itself:

| | App | Full system |
| --- | --- | --- |
| For | Your computer, in a window | A device on the wall that does nothing else |
| Installation | Run the program | Write the image to the disk, which is erased |
| Assistant, voice, modules, widgets, history | Yes | Yes |
| Wi-Fi, time, SSH, factory reset | In the computer's own system | On the screen or in the admin page |
| Updates | By replacing the program | Signed, over the network or from a USB stick |
| On-screen keyboard | No, the computer has its own | Yes |
| Encrypted data | Depends on the computer | Yes, with a TPM 2 chip |

**Settings > About** tells you which mode you are in. The rest of this guide describes the full system; in the app, the missing settings are the ones your computer already handles.

## What you need

| Item | Details |
| --- | --- |
| Mini PC | x86\_64, no more than about ten years old, UEFI boot, Secure Boot turned off, 2 GB of memory, a disk of 4 GB or more |
| Screen | Touch, at least 800 × 480, landscape. The display scales with the screen, and cards go from one column to four in 4K |
| Network | Ethernet cable, or Wi-Fi with a recent Intel chip |
| Sound | USB or built-in microphone and speaker, to talk. Without them, you type |
| TPM 2 chip | Optional. If present, it encrypts the device's data |
| A language model | [Ollama](https://ollama.com) on a computer at home, or an online service |
| Voice services | Optional: transcription, speech, wake word |

The device runs neither the model nor the voice itself: another computer on the network, or an online service, takes care of it.

### Prepare your home services

On the computer that will do the work, with Docker. These services have no password and no encryption: keep them on your own network.

```sh
# Transcription: your speech to text
docker run -d --restart unless-stopped -p 10300:10300 -v whisper:/data rhasspy/wyoming-whisper --model small-int8 --language en
```

```sh
# Speech: Albert's voice
docker run -d --restart unless-stopped -p 10200:10200 -v piper:/data rhasspy/wyoming-piper --voice en_US-lessac-medium
```

```sh
# Wake word, optional: open the microphone without touching the screen
docker run -d --restart unless-stopped -p 10400:10400 rhasspy/wyoming-openwakeword
```

For Ollama, download a model that can call tools (`ollama pull qwen3:8b`) and make it listen on the network with the variable `OLLAMA_HOST=0.0.0.0`.

## Install

Download the [installation image](./#version) and unzip it: you get `albertos-x86_64.img`.

> **This erases the mini PC's entire disk.** Check the disk name twice.

1. Copy `albertos-x86_64.img` to a USB stick.
2. Start the mini PC from another stick holding a live Linux, such as Ubuntu, without installing it.
3. In the BIOS settings, turn off Secure Boot.
4. Open a terminal and find the internal disk:

   ```sh
   lsblk -o NAME,SIZE,MODEL
   ```

5. Write the image, replacing `DISK` with that name, for example `nvme0n1` or `sda`:

   ```sh
   sudo dd if=albertos-x86_64.img of=/dev/DISK bs=4M status=progress conv=fsync
   ```

6. Shut down, remove the sticks and turn the mini PC back on. The welcome screen appears.

On first start, AlbertOS creates the data space on the rest of the disk, and encrypts it if the machine has a TPM 2 chip.

### As an app, without erasing anything

You need Rust ([rustup.rs](https://rustup.rs)) and the source code.

```sh
rustup target add wasm32-wasip2
```

```sh
scripts/demo.sh
```

This is an imaginary home, with a fake model and a fake voice. To use it with your real services:

```sh
scripts/build-modules.sh ~/.local/share/albertos/modules
```

```sh
cargo run --release -p albertos
```

## First start

1. **Language.** Choose yours from the list: everything after that appears in it right away.
2. **Admin code.** Choose one with at least 6 letters or digits. It protects the page where everything is set up.
3. **Network.** If a cable is already plugged in, this step is skipped. Otherwise, choose your Wi-Fi. If there is neither Wi-Fi nor a cable, the screen says so and carries on by itself as soon as a cable responds.
4. **Sound.** Choose the speaker and microphone from their lists, then try them: a sound is played, and what you say into the microphone is played back. Set the volume and the microphone sensitivity with the sliders. You can change all of this later in **Settings > Sound**.
5. **QR code.** Scan it with a phone on the same network: it opens the admin page.

The browser warns that the connection is not secure: the device made its own certificate. Choose "Advanced", then "Continue". To check that you really are talking to your device, compare the certificate's fingerprint with the one in **Settings > About**.

## Set up the assistant, voice and modules

Open the address shown in **Settings > About**, or `https://albertos.local:8080` if your network knows that name. Nothing is applied until you choose **Save**.

### Assistant

| Provider | What to fill in |
| --- | --- |
| Ollama | Address `http://computer:11434/v1` and the model's name |
| Claude, OpenAI, OpenRouter, Gemini | API key and model. Your requests then go to that service, and the screen says so |
| Another OpenAI-compatible service | Address, model and key |

A **fallback model** takes over if the first one is down. The **extra instructions** describe your home or the tone you want.

### Voice

Enter the address of each service: `computer:10300` for transcription, `:10200` for speech, `:10400` for the wake word. Without transcription, you type; without speech, answers stay on the screen.

### Modules

A module adds abilities. A new device has none: **Install a module** adds a `.wasm` file.

1. Read what the module asks for: the addresses it wants to reach and its tools.
2. **Allow this module.** It can only reach the addresses you permit.
3. Fill in its settings, then choose for each tool: **Free**, **Ask on the screen** or **Off**.

If a module's file changes, the module stops and asks for your approval again.

**Home Assistant:** in your Home Assistant profile, on the Security page, create a long-lived access token. Paste it into the module along with the address, then choose which entities can be seen and controlled, for example `light.*, climate.living_room`. **Entities always shown** selects those on the home page; if empty, it shows the first 40, one card per Home Assistant area. An entity hidden in Home Assistant is neither shown nor found by the assistant, and each sensor keeps the display precision set there. Locks, alarms, garage doors and scenes always require a touch on the screen: the assistant cannot operate them on its own. Scenes can be freed in the settings.

To adjust a device from its card, add it to the **controllable entities**, under the **Control a device** tool: `light.*, fan.*, climate.*, media_player.*, cover.*`. A dimmable light, a multi-speed fan, a thermostat or a media player then gets its slider and buttons. While on, a color light also has buttons under its slider, to switch from brightness to color or to white, warm or cool. The assistant can do it too: “Make the living room blue.” Other devices have controls too: blind position and tilt, humidity, numbers and lists (`humidifier.*, number.*, select.*, input_number.*, input_select.*`), vacuums (`vacuum.*`), updates (`update.*`) and alarms (`alarm_control_panel.*`). Updates and alarms always ask for confirmation. An alarm that needs a code is controlled in Home Assistant.

Only install modules whose author you know: an allowed module reads its settings and can send them to the addresses you permitted.

## Everyday use

- **Talk:** touch **Talk** or say the wake word. Start speaking again to interrupt an answer.
- **Write:** the keyboard button opens an on-screen keyboard. The text appears above the keys and is only sent with ✓.
- **Follow-up:** if Albert asks a question, it listens again by itself. Change this in **Settings > Conversation**: always, or never.
- **Back to the home page:** after a minute without activity, the conversation closes.
- **Sounds:** two rising notes mean it is your turn to speak, a soft pulse that Albert is thinking, three lively notes that an action is done, two falling notes that you cancelled. **Settings > Notifications > Sounds** turns them all off.
- **History:** read a conversation again, search for a word or a date ("December 23"), delete one or all of them. They also disappear from the admin page, and Albert forgets them.
- **Confirmation buttons:** a sensitive action waits two minutes at most, then is cancelled.

### Timers, reminders and checks

Ask for them by speaking or typing:

| You say | Albert |
| --- | --- |
| "Set ten minutes for the pasta" | Shows a countdown under the time, then rings, with a two-second pause between rings, until you stop it, for one minute at most |
| "Remind me to take out the bins every Tuesday at 8 pm" | Shows and reads the reminder at that time. **In 10 min** postpones it |
| "Check the house every hour and tell me if anything needs doing" | Works silently. A notification only comes if there is something to report, and disappears once the problem is solved |
| "Add five minutes", "cancel the dentist reminder", "what's coming up?" | Changes or lists them |

Open notifications by touching the badge under the time, swiping down from the top of the screen, or clicking the small white bar at the top. Upcoming items are there too. **Discuss** opens a conversation about what a check found.

- **After a shutdown or power cut**, timers and reminders resume. Anything that came due in the meantime is announced as missed.
- **A check uses your model every time.** With an online service, it is billed: choose the interval accordingly, 5 minutes at least.
- **A check can act** with the tools left free, such as turning off a light. A lock will always wait for your touch: the notification says so.
- **To avoid being disturbed**, choose your hours: see [Do not disturb](#do-not-disturb).

### Do not disturb

During this period, notifications wait in the panel: no banner, no sound, nothing read aloud. A moon appears near the time. You can still talk to Albert. In **Settings > Notifications**, or in the admin page:

- **When:** never, every day between two times (10 pm to 7 am to begin with), or from now until you stop it.
- **Let timers and reminders ring:** on to begin with, since you chose their time.
- **Turn off the screen:** it goes black after 5 minutes without a touch. A touch wakes it without triggering what is underneath; so does your voice or a timer. It goes back to sleep 5 minutes later.

With the full system, a built-in screen's backlight also turns off. An HDMI monitor stays on and only shows black.

### Module notifications

A module can notify you on its own, for example about an appointment or an email. For each kind of notification, choose in **Settings > Notifications** or on the module's card in the admin page:

- **Show and play a sound.**
- **Keep silently:** it waits for you in the panel.
- **Analyze with the assistant:** it reads the notification with your instruction, such as "Tell me if I need to reply, ignore ads", and only shows what matters. It uses your model, 12 times an hour at most.
- **Show nothing.**

An email may contain a trap meant for the assistant. The analysis treats it as plain text and has no access to tools. Only allow it tools, in the admin page, for a source that you alone feed.

### Arrange the home page

**Settings > Widgets > Move widgets**, then drag each widget. The crossed-out eye hides it. **Done** keeps the layout.

In **Settings > Widgets**, a module's switch follows its widgets: it turns off with the last one and back on with the first.

### Screen settings

| Page | For |
| --- | --- |
| Widgets | Show, hide, move |
| Conversation | Listening again and history |
| Notifications | Sounds, reading aloud, do not disturb and screen off, choice for each kind of notification |
| Sound | Microphone and speaker, volume and sensitivity, with a test |
| Themes | Ten themes, five dark and five light; reduced motion |
| Language | French, English, Spanish, Italian or Portuguese, for the screen, the voice, the answers and the log. Also on the welcome screen, and in the admin page under Screen |
| Network (full system) | Addresses and Wi-Fi |
| Date and time | Time zone; in the full system, automatic or manual time |
| Update (full system) | Check, install, install at night |
| About | Admin address and code, version, factory reset |

## Update

In the app, rebuild or replace the program. For the full system:

- **Over the network:** a button in **Settings > Update**. **Install at night** does it by itself around 3:30 am.
- **Version address:** the image usually has it already. Change it in the admin page, on the **Device** page; if empty, the device stops looking.
- **By USB stick, without Internet:** download the [update](./#version) and copy `albertos-x86_64-VERSION.raucb` to the root of a FAT32, exFAT or ext4 stick, without renaming it. Plug it in: the update is offered in **Settings > Update**.

The device refuses a version not signed by the maker of your image, and any older version. If the new one does not start properly, it goes back to the previous one by itself. Your settings are kept.

## Your data

- Everything stays on the device, except what you send to an online service you chose.
- Sound from the microphone is never kept.
- History keeps the text and widgets, without photos or buttons. Turning off **Keep history** deletes the conversations and stops keeping them.
- The log keeps the modules' last 20,000 exchanges, for troubleshooting. It may show the state of your home. **Delete conversations and log**, in the admin page, empties both after confirmation. Deleting something on the screen does not affect the log.
- With a TPM chip, a removed or copied disk is unreadable. The whole device, however, starts without asking for anything: anyone who takes it can still see what it shows.

**Giving away or selling the device:** **Settings > About > Reset the device** erases settings, conversations, tokens, added modules, Wi-Fi and SSH keys. The system version stays the same.

## Troubleshooting

| Problem | What to do |
| --- | --- |
| Forgotten admin code | It is shown in **Settings > About** |
| "Too many attempts" when signing in | Wait for the time shown, from 30 seconds to 15 minutes |
| The admin page does not open | Is AlbertOS running? Same network? Address starting with `https://`? Compare with **About** |
| The Talk button is greyed out | No transcription is set in **Voice** |
| A microphone, screen or disk isn't recognised | In the admin page, open **Hardware**, then **Copy the report** to ask for help |
| Albert hears nothing | In **Settings > Sound**, try the microphone, turn up the sensitivity, then another device from the list |
| "The service rejected the request" | Check the address, the model's name and the key in **Assistant** |
| An answer is slow or wrong | Admin page, **Conversations**: every step is there, with its duration |
| A module is "Down" | Its message is on its card; the details are in **Log** |
| A scheduled check says nothing | That is normal if there is nothing to report. Admin page, **Reminders and tasks** > **Run now**, then read the result in **Conversations** |
| An update is refused | File from another source, older, or renamed |

To go further, open SSH in **Device** with your public key, then `ssh root@address`. SSH gives full rights: close it afterwards.
