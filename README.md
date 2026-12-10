# Emendo

**Spelling, grammar and style suggestions in any app, powered by your own language model.**

Emendo is a writing assistant like Grammarly, for organisations that must not send their texts to a cloud service. It checks what you type in Mail, Word, Outlook, Teams, Slack, the browser and other apps. The checking is done by a language model on your own server: any OpenAI-compatible API, such as vLLM, SGLang, Ollama, llama.cpp or LM Studio. Your texts stay in your network.

![A suggestion card at an underlined word](docs/images/card.png)

## Features

- **Suggestions while you type.** Mistakes are underlined right in the app, coloured by category. Rest the cursor on an underline to see the suggestion with a short explanation. One click applies it; formatting and undo keep working.
- **Your own categories.** By default Emendo checks *Correctness*, *Clarity* and *Style & tone*. Each category is a prompt you can edit or turn off, and you can add your own.
- **"Wrong" teaches Emendo.** Click *Wrong* on a suggestion that is wrong, and optionally say why. Emendo hides it for good and passes such cases to the model as counter-examples, so similar suggestions become rarer.

  ![Feedback after marking a suggestion as wrong](docs/images/wrong.png)

- **Rewrite a selection.** Select some text and a handle appears next to it. It opens a card that rephrases, translates, shortens, or makes the text friendlier or more formal. *Revise with AI* takes your own instruction. The modes can be edited, and you can add your own.

  ![The rewrite card at a selected sentence](docs/images/rewrite.png)

- **Improve with a shortcut.** A shortcut (by default <kbd>⌃⌥E</kbd> on macOS, <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> on Windows) applies every suggestion in the selection, or in the paragraph at the cursor, without opening a card.
- **LanguageTool (optional).** A [LanguageTool](https://languagetool.org) server adds a fast rule-based check. The model reviews each finding in context before it is shown, and drops the wrong ones (names flagged as misspelled, for example).
- **Long documents.** Emendo checks the paragraph you are working on and the text on screen. *Check Whole Document* in the menu of Emendo's icon checks all of it.
- **Status at a glance.** Emendo's icon sits in the menu bar on macOS and in the notification area of the taskbar on Windows. A green dot means Emendo is checking in the app in front. A red dot means something is wrong, for example the server cannot be reached. You can turn Emendo off per app, permanently or for an hour. Terminals, code editors and password managers are off by default, and password fields are never read.
- **All 24 official languages of the EU.** Emendo checks texts in any of them, and its interface speaks each of them. Under *Settings → General* you choose the languages you write in: LanguageTool checks those (it has no rules for Bulgarian, Croatian, Czech, Estonian, Finnish, Hungarian, Latvian, Lithuanian or Maltese; texts in these are checked by the model alone).

## Installation

### macOS

1. Download the DMG from [Releases](https://github.com/chrispahm/emendo/releases/latest) and drag Emendo into *Applications*. It needs macOS on Apple Silicon.
2. Start Emendo. It lives in the menu bar and has no Dock icon.
3. Allow Emendo in **System Settings → Privacy & Security → Accessibility**. Emendo needs this to read and edit the text field you type in.
4. Enter your server under *Settings → Language model*.

### Windows

1. Download `Emendo_<version>_x64-setup.exe` from [Releases](https://github.com/chrispahm/emendo/releases/latest) and run it. It installs Emendo for your user account, without administrator rights.
2. The installer is not code-signed yet, so Windows SmartScreen may warn about an unknown publisher. Click *More info → Run anyway*.
3. Emendo starts with Windows. Its icon is in the notification area of the taskbar (possibly behind the ^ arrow). Windows needs no extra permission.
4. Enter your server under *Settings → Language model*.

On Windows Emendo works in Word, Outlook, PowerPoint text boxes, Edge, Chrome, Firefox, Notepad and most other apps whose text fields support UI Automation. Fields of older .NET (WinForms) apps and PowerPoint's notes are not checked yet, and apps that run as administrator cannot be read.

Emendo updates itself when a new release comes out.

## Settings

Open the settings from Emendo's icon in the menu bar (macOS) or the notification area (Windows). Changes are saved right away.

| Page | What you set there |
|---|---|
| **General** | Language of the interface, the languages of your texts, start at login, the shortcut for *Improve selection*. |
| **Language model** | Provider, server URL, model (empty: the server's first model) and API key. *Debounce* is how long Emendo waits after you type before it checks. *Temperature* sets how much the model's answers vary. |
| **LanguageTool** | Server URL. Your dictionary: words that are never flagged as misspelled. The suggestions you marked as wrong, and LanguageTool rules you turned off. |
| **Categories** | What the model checks for: name, colour and prompt of each category. |
| **Rewrite** | The modes of the rewrite card and their instructions, and which tab the card opens with. `{language}` in an instruction is replaced by the target language chosen in the card. |
| **Apps** | Apps in which Emendo reads and checks nothing. |
| **Diagnostics** | Where a check stops, if it does. Error reports and telemetry, both off until you agree. |
| **What's new** | The changes of each version. Below it in the sidebar: the version you run and *Check for updates*. |
| **About Emendo** | Links to the source code, the issues and all releases; the licence (EUPL-1.2). |

![Language model settings](docs/images/settings-model.png)

![Category settings](docs/images/settings-categories.png)

Cloud providers (OpenAI, Anthropic, Gemini, Mistral, OpenRouter) can be selected as well. The settings then point out that your texts go to that provider.

### Settings for your organisation

Emendo keeps its settings in `~/Library/Application Support/org.emendo.app/settings.json` on macOS and in `%APPDATA%\org.emendo.app\settings.json` on Windows. To give colleagues your server, model, categories and rewrite modes, send them that file without your personal entries (`dictionary`, `wrong_suggestions`, `disabled_rules`, the `telemetry_*` switches). They quit Emendo, copy it there, and start Emendo again.

For your own builds, a `settings.json` in `src-tauri/preset/` is built into the app, and a new installation starts with it. See [src-tauri/preset/README.md](src-tauri/preset/README.md). The releases here have no preset.

### LanguageTool server

```bash
docker run -d --name languagetool --restart unless-stopped -p 8010:8010 \
  -v "$HOME/languagetool/ngrams:/ngrams:ro" \
  -e Java_Xms=1g -e Java_Xmx=6g -e langtool_languageModel=/ngrams \
  -e langtool_pipelineCaching=true -e langtool_pipelinePrewarming=true \
  erikvl87/languagetool:latest
```

The [n-gram data](https://languagetool.org/download/ngram-data/) (available for German, English, Spanish, French, Italian, Dutch and Portuguese, among others) helps with confusions such as *das/dass*. The server has no authentication, so run it only inside your network.

## Development

Emendo is a [Tauri 2](https://tauri.app) app: Rust for the accessibility access and the requests to the model, plain JavaScript for the interface.

```bash
npm install
npm run dev:app      # builds and starts "Emendo Dev.app"; the interface reloads on save
npm test             # JavaScript tests
cargo test --manifest-path src-tauri/Cargo.toml
```

`dev:app` signs the dev app with your Apple Development certificate, so the Accessibility permission survives rebuilds. Allow `~/Library/Developer/Emendo/Emendo Dev.app` once under Accessibility.

On Windows, start the app with `npm run tauri dev` instead (`dev:app` is for macOS). Rust works with the MSVC toolchain (Visual Studio Build Tools with *Desktop development with C++*) or the GNU toolchain. Run it from a normal, non-elevated terminal: an elevated Emendo would also reach administrator windows, which a normal installation cannot.

While `npm run dev` runs, you can try the interface in a browser with sample data:

- http://127.0.0.1:1420/?window=overlay: the suggestion card (`&selection=1` for the rewrite card)
- http://127.0.0.1:1420/?window=main: the settings (`&lang=de` for German)

**Releases.** Raise `version` in `src-tauri/tauri.conf.json` and push it to `main`. The *Release* workflow builds, signs and notarizes the macOS app and creates the GitHub release with the DMG and the update files. Then it builds the Windows installer and adds it to the same release, with its entry in `latest.json`. If only the Windows build fails, fix it and push again without raising the version: the workflow adds the installer to the existing release.

To release by hand: `npm run release -- --publish` on a Mac (needs a "Developer ID Application" certificate, the update key `emendo-updater.key` and the notarization password in the keychain: `security add-generic-password -a "<apple-id>" -s emendo-notarize -w`), and `scripts\release-windows.ps1 -Publish` on Windows (needs the same update key and the GitHub CLI).

## License

[European Union Public Licence 1.2](LICENSE) (EUPL-1.2).
