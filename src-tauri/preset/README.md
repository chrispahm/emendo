# Preset settings

Put a `settings.json` here (same format as
`~/Library/Application Support/org.emendo.app/settings.json`) to build it into
the app: a fresh install, without settings of its own, starts with it. The
dictionary, the UI language and the last translation language are not taken
over. The file is not in git, so internal server addresses stay out of the
repository.

To use your own settings:

```bash
cp ~/Library/Application\ Support/org.emendo.app/settings.json src-tauri/preset/
```

Without the file the app starts with the built-in defaults.
