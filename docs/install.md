# Install

The Windows build is a zip. The install script copies it into the current user's profile. It does not ask for admin rights and does not change Windows settings.

## Build the zip

On Windows, from the repository root:

```text
powershell -File scripts/pack.ps1
```

That writes `dist/orchestre-gui-windows-x64.zip` with `orchestre-gui.exe`, `orchestre-fake.exe`, this note, and `scripts/install.ps1`.

## Install for the current user

```text
powershell -File scripts/install.ps1 -Zip dist/orchestre-gui-windows-x64.zip
```

The script copies the programs to `%LOCALAPPDATA%\Orchestre\gui` and adds a Start menu shortcut named Orchestre. Uninstall by deleting that folder and the shortcut.

## First launch

Start Orchestre from the Start menu, or run `orchestre-gui.exe`. The window talks to `orchestre serve` on `\\.\pipe\orchestre-<user SID>`. If that pipe is not already there, the window starts `orchestre serve` when it can find `orchestre.exe`. If serve cannot be started, the window starts the fake server on `127.0.0.1` and says so in the session list. The GUI does not scrape `orchestre chat` or `orchestre run`.

`orchestre-gui.exe --demo` runs one fake turn.

Settings are `%APPDATA%\Orchestre\gui.toml`. The API key stays in the orchestrator's own store. The GUI never reads or writes it.
