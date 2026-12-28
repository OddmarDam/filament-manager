# Filament Manager for Creality K2 + CFS

A Linux desktop app (Rust, egui; a lightly tested Windows build too) for keeping filament presets in order between
**Creality Print** or **OrcaSlicer**, the **Creality cloud** and a **K2 / K2 Plus / K2 Pro with CFS**.

Unofficial and not affiliated with Creality. It edits Creality Print preset files and, over root SSH,
the printer's own material list. It makes a backup before every change, but use it at your own risk.

![Main window: filaments, where each one lives, and the CFS slots](docs/screenshots/main.png)

**How to use it:** see the [manual](docs/MANUAL.md).

## Why

One filament lives in four places that drift apart: Creality Print's system presets, your user presets,
the Creality cloud, and the printer's material list (which feeds the touchscreen and the CFS slots).
The printer downloads user presets from the cloud and never removes old ones, so its list fills up
with duplicates and `- Copy(1)` leftovers. Third-party spools are not recognised by the CFS's RFID
reader, so their slots have to be set by hand. [docs/protocol.md](docs/protocol.md) explains how it
all fits together.

## What it does

- **Overview**: every filament with where it lives (local / cloud / printer ×N / CFS slot) and problems
  flagged: duplicate printer entries, printer entries whose preset is gone, `Copy(n)` presets, presets
  the printer can't see, presets for other nozzles. Click one for its effective settings and what it
  changes from its parent. **Right-click a filament** (or use **Actions ▾** above its details) for
  everything you can do with it: edit, calibrate, compare, copy, rename, delete, add to or remove from
  the printer.
- **Rename** a filament: its spools, calibration log, cloud copy and printer entry follow the new name.
- **CFS slots**: set a slot's name, colour, temperatures and pressure advance from one of your presets.
  During a print you can set the other slots too (the touchscreen won't), so a spare spool can take over
  when the one in use runs out.
- **New filament** from [SpoolmanDB](https://github.com/Donkie/SpoolmanDB), from scratch, or from an
  OrcaSlicer / Bambu / Creality profile file. Creates a Creality Print preset that inherits from the
  matching Creality preset for your printer, and can add it to the printer's list.
- **Calibrate**: walks you through Creality Print's calibration tests in order (flow pass 1 and 2,
  pressure advance, max volumetric speed, and optionally temperature and retraction), tells you what
  to read off each print, works out the new value and saves it to the preset. Keeps a log per filament.
- **Edit values** (flow, pressure advance, temperatures, ...) by hand; optionally updates the printer too.
- **OrcaSlicer**: pick the slicer in the top bar; everything above works the same with OrcaSlicer's presets.
  "Copy to OrcaSlicer" / "Copy to Creality Print" makes the same filament in the other slicer, on top of
  that slicer's own preset for the material and printer, so a filament calibrated once works in both.
  With OrcaSlicer picked, "Get from Creality Print…" copies several at once. Filaments made for OrcaSlicer
  are standalone presets with an ID of their own, which Orca's CFS sync needs to pick them.
- **Printer list**: add, update or remove filaments in the printer's material list (root SSH), and clean
  it up: "Remove duplicates" keeps one copy of each filament, "Remove from printer" drops filaments you no
  longer have in the slicer.
  A filament goes in under its own brand (the preset's vendor), so the touchscreen and the CFS slot show
  e.g. "Anycubic" instead of "Generic", and the CFS no longer treats two black PLAs of different brands as
  the same spool for auto-refill. The way to add brands comes from
  [k2-custom-filament-brands](https://github.com/biycash/k2-custom-filament-brands). To add them as Generic
  instead, untick "Own brands on the printer" in **Settings**.
  A firmware update resets the printer's list to the factory one. The app remembers what it put there,
  and when those filaments are gone it offers to put them back in one go, with their old ids, so CFS slots
  set to them work again (`filament-manager restore` does the same from a terminal).
- **Print status**: the CFS panel shows what the printer is doing: progress, layer, time left and
  temperatures.
- **Spools**: an inventory of your spools, grams left by weighing, and "To slot" to load one into the CFS.
- **Several computers**: in **Settings**, choose a shared folder (a NAS share, Dropbox, OneDrive, Google
  Drive) and point every computer at it. It holds the spool inventory, the calibration log and your
  filaments (the slicer's user presets, for Creality Print and OrcaSlicer), so no Creality cloud is
  needed. A save never overwrites a change made on another computer meanwhile; while the folder
  can't be reached, the app shows the last copy and doesn't save. Filaments sync at startup, on
  Refresh, when the slicer saves one and when another computer changes them: a filament changed on one computer is copied to
  the others, one changed on two computers is kept as it is on both until you choose which version
  to keep, and one deleted on one computer is deleted on the others (backups first, always). The
  app doesn't write into the slicer's folder while the slicer is open; those changes wait until it
  closes. If Creality Print's "Sync user presets" is on too, turn it off so the two don't fight.
- **Tidy printer**: delete old print files and logs (shows what it will delete first).
- **Updates**: at startup the app asks GitHub whether a newer release is out (turn it off in the
  Updates window, under the version number in the top bar). "Install and restart" downloads the new
  version, checks it against its `.sha256` file and its signature, and replaces the program in place.
  Only releases signed with the project's release key are installed (`assets/release-signing.pub`).
  `filament-manager update` does the same from a terminal.
- **Printer access** (Settings → Set up access…): sets up the root SSH login the printer list and Tidy need. Type the root password
  once; the app adds its own key to the printer and tests the connection. The password isn't saved.
- **Settings** (⚙ in the top bar): printer address and model, printer access, own brands, which
  slicer, the Creality cloud list, the shared folder and update checks in one window. The top bar
  keeps quick switches for the slicer, printer address and model.

| Right-click a filament | Rename it |
|---|---|
| ![Right-click menu](docs/screenshots/menu.png) | ![Rename](docs/screenshots/rename.png) |

| New filament from SpoolmanDB | Calibration helper |
|---|---|
| ![New filament](docs/screenshots/new-filament.png) | ![Calibrate](docs/screenshots/calibrate.png) |

![Spools inventory](docs/screenshots/spools.png)

## Requirements

- Linux with Creality Print 7.x (the flatpak, or a native install using `~/.config/Creality/Creality Print`),
  and/or OrcaSlicer 2.5 (flatpak or `~/.config/OrcaSlicer`). OrcaSlicer 2.5 keeps its system presets in
  binary `.opc` bundles; the app reads the filament presets from them (see `src/orca.rs`).
- Or Windows with Creality Print 7.x / OrcaSlicer 2.5 in `%APPDATA%` (see below: lightly tested).
- A K2-series printer with CFS on your network (websocket port 9999, Moonraker port 7125). See
  [Printers](#printers) for which models.
- For the printer list and Tidy: root access turned on in the printer's settings, and an SSH key the
  printer accepts in `/etc/dropbear/authorized_keys`. **Settings → Set up access…** installs one
  with the root password, or add your own key there.
- Turn off "sync user presets" in Creality Print if you don't want presets uploaded to the cloud.

## Printers

| Printer | Status |
|---|---|
| K2 Pro + CFS | Tested: this is the printer the app is developed on. |
| K2 Plus + CFS | Should work: same firmware family, with the same folders and root access. Not tested yet. |
| K2 + CFS | Should work, for the same reason. Not tested yet. |
| K2 SE | Not supported yet: it runs Creality's K1 firmware, not the K2 one. |
| K1, K1C, K1 Max, K1 SE with CFS | Not supported yet: the printer keeps its filament list in another folder (`/usr/data/...` instead of `/mnt/UDISK/...`), and stock K1 firmware has no Moonraker. |

Most of the app doesn't depend on the model: the slicer presets, the cloud comparison and the spools work
with any printer. The CFS slots, the printer's filament list, print status and Tidy are the parts that
need a K2-series printer.

Have a K2 Plus or K2? Please open an [issue](https://github.com/OddmarDam/filament-manager/issues) and say
whether it works, so this table can be updated. Have a K1-series printer with CFS and would like it
supported? Open an issue too: support is possible, but needs someone with that printer to test it.

## Download

Downloads for Linux and Windows are on the [Releases](https://github.com/OddmarDam/filament-manager/releases)
page. See the [code signing policy](#code-signing-policy). After the first install the app updates itself (**Check for updates…**), so you only do this once.

### Linux

Built on Ubuntu 22.04, so it runs on most current x86-64 distributions (Ubuntu, Debian, Fedora, Mint,
Arch, ...). It is one program with no other dependencies; the printer list and Tidy also need the `ssh`
client, which almost every distribution has.

**Ubuntu, Debian, Mint:** each release has a `.deb`, `filament-manager-<version>-linux-x86_64.deb`.
Download it and open it, or run `sudo apt install ./filament-manager-*-linux-x86_64.deb`. It adds the menu
entry too. A copy installed this way doesn't update itself: install the next release's `.deb` the same
way (the app says when there is one).

**Any distribution**, without installing anything system-wide:

**1. Download** `filament-manager-<version>-linux-x86_64.tar.gz` (and, if you want to check it, the
`.sha256` file next to it). Any one of these works:

- **In the browser:** open the latest release on the
  [Releases](https://github.com/OddmarDam/filament-manager/releases/latest) page and click the file under
  *Assets*. It lands in `~/Downloads`.
- **In a terminal, with curl** (no GitHub account or tools needed); this fetches the latest version:

  ```
  cd ~/Downloads
  curl -s https://api.github.com/repos/OddmarDam/filament-manager/releases/latest \
    | grep '"browser_download_url"' | grep -o 'https://[^"]*linux-x86_64\.tar\.gz\(\.sha256\)\?"' \
    | tr -d '"' | xargs -n1 curl -sSLO
  ```

- **With the GitHub CLI**, if you have it:

  ```
  cd ~/Downloads
  gh release download --repo OddmarDam/filament-manager --pattern '*linux-x86_64.tar.gz*'
  ```

Optional check that the download is intact (run in `~/Downloads`; it should say `OK`):

```
sha256sum -c filament-manager-*-linux-x86_64.tar.gz.sha256
```

**2. Unpack it into a folder of its own.** Use a folder in your home directory with a fixed name, so the
menu entry keeps working after updates, and so the app can replace itself when it updates (it must be
able to write there; don't put it in `/opt` or `/usr`):

```
mkdir -p ~/.local/opt
tar xzf filament-manager-*-linux-x86_64.tar.gz -C ~/.local/opt
mv ~/.local/opt/filament-manager-*-linux-x86_64 ~/.local/opt/filament-manager
```

**3. Add it to the menu** (optional, but recommended): this adds "Filament Manager" with its icon to the
applications menu (KDE, GNOME, Cinnamon, XFCE, ...), for your user only:

```
~/.local/opt/filament-manager/tools/install-desktop.sh
```

**4. Start it** from the menu, or with `~/.local/opt/filament-manager/filament-manager`.

On the first start it finds Creality Print and/or OrcaSlicer by itself. Enter the printer's name or IP in
the top bar. For the printer list and Tidy, open **Settings → Set up access…** once (see Requirements).

**Updating:** **Check for updates…** (or the green "available" button in the top bar) downloads the new
version, checks its signature and replaces the program in the same folder. To update by hand instead,
unpack the new download over the old folder.

**Uninstalling:**

```
rm -rf ~/.local/opt/filament-manager
rm -f ~/.local/share/applications/filament-manager.desktop
rm -f ~/.local/share/icons/hicolor/*/apps/filament-manager.*
```

The app's settings, backups and spool inventory are in `~/.config/filament-manager` and
`~/.local/share/filament-manager`; delete those too if you don't want to keep them. Your slicer presets
are not touched.

### Windows (lightly tested)

Each release has an installer, `filament-manager-<version>-windows-x86_64-setup.exe`: run it and it adds
Filament Manager to the Start menu (and, if you tick it, the desktop). It installs for your user only, so
it doesn't ask for admin rights, and the app keeps updating itself as usual. Uninstall it from
*Settings → Apps → Installed apps*. If you'd rather not install anything, the same release has
`filament-manager-<version>-windows-x86_64.zip`: unzip it anywhere and run `filament-manager.exe`.
Reports in the issues are very welcome, working or not.

Caveats:

- **Only tested in a Windows 10 virtual machine.** There it starts, finds Creality Print 7.3 and
  OrcaSlicer 2.5, creates a filament, copies it to the other slicer and deletes one. Nothing that talks to
  a printer (CFS slots, printer list, Tidy) has been tried on Windows, and neither have real graphics
  drivers. Back up your Creality Print folder yourself before the first run, rather than relying only on
  the app's own backups.
- **The folders are assumed, not checked.** It looks for Creality Print in
  `%APPDATA%\Creality\Creality Print\<version>` and OrcaSlicer in `%APPDATA%\OrcaSlicer`. A portable or
  otherwise relocated install won't be found.
- **Close Creality Print / OrcaSlicer before editing presets.** Windows locks open files more strictly
  than Linux, so a write can fail while the slicer has a file open. The slicer can also overwrite changes
  when it exits.
- **SmartScreen and antivirus warnings.** The `.exe` isn't code-signed, so Windows will say "Windows
  protected your PC": choose *More info → Run anyway*. Check the download against its `.sha256` file
  (`Get-FileHash <file>`) if you want to be sure it's the one from the release.
- **SSH (printer list and Tidy) uses Windows' own OpenSSH client.** It's included in Windows 10 (1809 and
  later) and 11 as the optional feature "OpenSSH Client". **Settings → Set up access…** installs the app's own key;
  your own key in `%USERPROFILE%\.ssh` works too. Windows' OpenSSH can't share one connection between
  calls, so each SSH step opens a new one. Intrusion prevention on the network (e.g. UniFi IPS) is then
  more likely to block port 22 for a few minutes during a big Tidy.
- **x86-64 only.** There is no Windows on ARM build.
- The app's own settings, backups and inventory live in `%APPDATA%\filament-manager\`.

## Using it with Creality Print

Both can be open at the same time. The one rule: **Creality Print reads its filament presets only
when it starts** (OrcaSlicer too).

- **Changes to presets** (New filament, Edit values, saving a calibration, Rename, Delete, Copy to the
  other slicer): make them in Filament Manager, then start the slicer, or restart it if it was open. On
  Windows, close the slicer first: Windows locks open files more strictly.
- **Everything else** (CFS slots, the printer's filament list, Tidy, Spools) only talks to the printer
  or the app's own files, so the slicer can stay open.
- **Don't edit the same preset in both at once.** Whichever saves last wins. The app notices presets
  changed in the slicer while it's open, and says when the slicer is running.
- **Calibrating:** the helper saves each value to the preset and asks you to restart the slicer before
  the next test, so the test uses the new value.
- **Creality cloud:** with "Sync user presets" on in Creality Print, the app marks the presets it
  changes for upload, and Creality Print uploads them the next time it starts or you save a preset.
  Without that mark, Creality Print would download the older cloud copy over them.

A typical session: open Filament Manager, make the preset changes, start Creality Print, and leave
both open while printing.

## Build and run

```
cargo build --release
./target/release/filament-manager   # or: tools/install-desktop.sh for a menu entry and icon
cargo test
```

Enter the printer's name or IP in the Printer field and pick your printer model; both are saved in
`~/.config/filament-manager/settings.json` (Windows: `%APPDATA%\filament-manager\config\settings.json`).
`K2_HOST` overrides the address.

Command line for scripted changes:

```
filament-manager push   "<preset>"             # add/update it on the printer's list
filament-manager delete "<preset>" [--printer] # delete the preset (backup first), optionally from the printer too
filament-manager set    "<preset>" key=value…  # set values in a user preset
filament-manager standalone "<preset>"         # give an OrcaSlicer preset its own ID, for Orca's CFS sync
```

**Screenshots** (Linux): `FM_SCREENSHOTS=docs/screenshots ./target/release/filament-manager` opens the
app on a made-up setup in a temporary folder (demo filaments, spools and calibrations, a simulated
printer), goes through the main views by itself, saves a PNG of each and quits. Your own settings,
presets and printer are not touched. It needs Creality Print installed (for Creality's system presets)
and a simulated printer's list in `~/.local/share/filament-manager/simulated-printer-start/`.

Backups go to `~/.local/share/filament-manager/backups/`, spools to `~/.local/share/filament-manager/spools.json`
(or to the shared folder chosen in Settings, together with the calibration log and a copy of the user
filament presets in `presets/creality-print/` and `presets/orcaslicer/`).

## Cloud

Comparing with the Creality cloud is off by default ("Also list my Creality cloud presets" in Settings). It uses Creality's unofficial
API with the login Creality Print already stored, and only reads.

## Code signing policy

The Windows downloads are not code-signed with a Windows certificate, so SmartScreen may warn the first
time you run them (**More info → Run anyway**). Every download is signed with the project's own release
key instead, and the app's updater refuses an update whose signature doesn't match.

- **Committers and reviewers:** [Oddmar Dam](https://github.com/OddmarDam)
- **Releases** are signed by hand by [Oddmar Dam](https://github.com/OddmarDam), on a machine that holds the key.

Releases are built from this repository by GitHub Actions ([build.yml](.github/workflows/build.yml)).

## Privacy

Filament Manager has no accounts, telemetry or analytics, and sends nothing about you or your use of it
anywhere. It only contacts other systems when you use a feature that needs them:

- **Your printer**, on your local network (CFS slots, the printer's filament list, Tidy).
- **GitHub**, to check for a new release (at startup unless turned off in the Updates window, or when you
  click **Check now**) and to download an update you choose to install.
- **SpoolmanDB** (`donkie.github.io`), to download the open filament database when you use it.
- **The Creality cloud**, only if you turn on "Also list my Creality cloud presets" in Settings; it only reads.

## Licence

MIT or Apache-2.0, at your option. The app's font, [Inter](https://github.com/rsms/inter), is under the
SIL Open Font License (`assets/fonts/Inter-LICENSE.txt`).
