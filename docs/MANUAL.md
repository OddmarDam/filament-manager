# Filament Manager: how to use it

A short guide to everyday use. For what the app is and how to install it, see the
[README](../README.md).

- [First start](#first-start)
- [The main window](#the-main-window)
- [Doing something with a filament](#doing-something-with-a-filament)
- [Adding a new filament](#adding-a-new-filament)
- [Setting a CFS slot](#setting-a-cfs-slot)
- [Calibrating a filament](#calibrating-a-filament)
- [Keeping track of spools](#keeping-track-of-spools)
- [Cleaning up the printer's filament list](#cleaning-up-the-printers-filament-list)
- [Using several computers](#using-several-computers)
- [Working alongside the slicer](#working-alongside-the-slicer)
- [Backups](#backups)
- [When something looks wrong](#when-something-looks-wrong)

## First start

1. Open **⚙ Settings** in the top bar.
2. Enter the printer's address (its name or IP, e.g. `192.168.1.50`) and pick your printer model.
3. Pick the slicer whose presets you want to manage: Creality Print or OrcaSlicer.
4. Click **Set up access…** and type the printer's root password once. The app puts its own key on
   the printer and tests it; the password is not saved. Without this you can still look at
   everything and edit presets, but not change the printer's filament list.
5. Pick dark or light under **Appearance**, or leave it on the desktop's choice.
6. Close Settings. The list fills in.

![Settings](screenshots/settings.png)

## The main window

![Main window](screenshots/main.png)

- **Left: the CFS.** One card per slot: what it holds, its temperatures and how much is left on the
  spool in it (if you track spools), plus humidity and what the printer is doing. During a print the
  slot feeding it has a blue frame.
- **Middle: your filaments.** One row per filament, wherever it lives:
  - **Local**: there is a preset for it in your slicer.
  - **Cloud**: it's in your Creality cloud account (tick **Also list my Creality cloud presets** in Settings to check).
  - **Printer**: how many times it's on the printer's filament list (×1 is right; ×2 is a duplicate).
  - **Slot**: the CFS slot(s) it's loaded in.
  - **Issues**: things worth fixing, in red or orange. Rows with issues come first. Tick **only
    problems** to see just those.
- **Right: details** of the filament you clicked: its settings, what it changes from the preset
  it's based on, its cloud copy and its printer entries.
- **Bottom:** how many filaments are in the slicer, the cloud and the printer.

**⟳ Refresh** reads everything again. The app also notices by itself when the slicer saves a preset.

## Doing something with a filament

**Right-click a filament** in the list, or select it and click **Actions ▾** at the top of the
details panel.

![Right-click menu](screenshots/menu.png)

| Action | What it does |
|---|---|
| **Edit values…** | Change flow, pressure advance, temperatures and so on by hand. |
| **Calibrate…** | Open the calibration helper for this filament (see below). |
| **Compare…** | Compare with the maker's values in SpoolmanDB and pick which to take over. |
| **Copy to OrcaSlicer / Creality Print** | Make the same filament in your other slicer. |
| **Rename…** | Give it a new name (see below). |
| **Delete…** | Delete the preset. Ticks let you remove it from the printer and the cloud too. |
| **Add / Update** (printer) | Put the filament on the printer's list, or send it your latest values. The touchscreen restarts (~30 s). |
| **Remove…** (printer) | Take it off the printer's list. Your preset stays. |

A greyed-out item says why when you hover over it, e.g. the printer is printing. Anything that
needs confirming opens a small box in the details panel.

**Using OrcaSlicer:** the list shows the filaments of the slicer picked at the top left. With
OrcaSlicer picked, **Get from Creality Print…** above the list copies the filaments you tick into
OrcaSlicer. If a note says that Orca's CFS sync can't pick some of your filaments, close OrcaSlicer and
click **Fix**: each one gets an ID of its own (backed up first). Without it, Orca uses its Generic
filament for that spool. Then start OrcaSlicer and sync again.
The filament's own colour is kept as a "Colour:" line in its notes there, so Orca doesn't draw it beside
the name: the number box shows the colour of the spool in that slot.

**Renaming** changes everything that uses the name: the preset, presets based on it, its spools,
its calibration log, the cloud copy and the printer's list (in one go, one touchscreen restart).
A CFS slot that holds it keeps showing the old name until you set the slot again.

![Rename](screenshots/rename.png)

## Adding a new filament

Click **＋ New filament** in the top bar.

![New filament](screenshots/new-filament.png)

1. Choose where to start:
   - **From SpoolmanDB**: search for the maker and colour (e.g. `sunlu petg black`) and click a hit.
     Temperatures, density and weight come from the maker's data.
   - **From a system profile**: start from one of the slicer's own presets, e.g. Generic PETG.
   - **From scratch**: just a brand and a material.
   - **From a profile file**: a profile you downloaded (OrcaSlicer, Bambu or Creality).
2. Check the name, colour and temperatures. Leave flow and pressure advance unticked until you
   calibrate: the preset then uses the values of the one it's based on.
3. Keep **Also add it to the printer's filament list** ticked if you want to load it in the CFS.
4. Click **Create preset**. It shows up in the slicer the next time you start it.

## Setting a CFS slot

Third-party spools have no RFID tag, so the CFS doesn't know what's in them.

1. Click **Edit** next to the slot in the CFS panel.
2. Pick the preset. Name, colour, temperatures and pressure advance are filled in from it.
3. Adjust the colour if needed and click **Write to slot**.

If the filament isn't on the printer's own list yet, the window says so and the button is **Add to
printer and write to slot**: it does both, and the touchscreen restarts once (about a minute in all).
It can't be done during a print. **Write as generic …** only sets the slot; the printer then shows it
as a generic filament.

![Slot](screenshots/slot.png)

### Adding a spare during a print

The printer's touchscreen won't change slots during a print, but the app can change every slot
except the one the print is feeding from. That's how you add a spare when a spool is running low:

1. Put the new spool in a free slot.
2. Click **Edit** on that slot. The window says which slot the print is using.
3. Click **Same as 1D** (the slot in use) and **Write to slot**. The green line confirms it's the
   spare.

When the spool in use runs out, the printer pauses for about two minutes, loads the spare and
carries on by itself. Auto-refill must be on (the CFS panel shows it).

**Tip:** the CFS refills an empty slot from another slot with the same material and colour. Two
black PLAs from different brands count as the same unless they are on the printer's list under their
own brands, which the app does by default.

## Calibrating a filament

Open **Calibrate…** on a filament (or **Calibrate…** in the top bar).

![Calibrate](screenshots/calibrate.png)

The steps are in the order they should be done; optional ones are marked. For each step:

1. Run the test it names from the slicer's **Calibration** menu, with this filament and its slot.
2. Read off the print what the helper asks for (a block number, a height on a tower, a measurement).
3. Type it in. The helper shows the new value and how it got there.
4. Click **Save to the preset**. Restart the slicer before printing the next test, so the test uses
   the new value.

Each result is logged with its date and shown under the step.

## Keeping track of spools

Click **Spools** in the top bar.

![Spools](screenshots/spools.png)

- **＋ Add spool** for each spool you own, with the preset it prints with, its weight and price.
- **Weigh on scale**: put the spool on a kitchen scale, type the weight and click **Set**. The app
  takes off the empty spool's weight and shows what's left.
- **Where**: note where the spool is; type it or pick it with **▾**. Nothing is sent to the printer.
  With a CFS slot here, that slot's card in the main window shows how much is left (as last weighed).
- **To slot** sets a CFS slot on the printer to this spool's preset and colour, and notes it under
  **Where**. The spool has to be in the slot already; empty slots are greyed out.
- **Used up** hides it; tick **show used-up spools** to see those again.

## Cleaning up the printer's filament list

The printer collects duplicates and leftovers over time.

- **Remove N duplicates…** under the top bar keeps one copy of each filament.
- Rows that are on the printer but no longer in your slicer offer **Remove from printer…**.
- **Tidy printer…** deletes old print files and logs; it shows what it will delete first.

The list is backed up before each change, and the touchscreen restarts once.

## Using several computers

In **Settings**, choose a shared folder (a NAS share, Dropbox, OneDrive or Google Drive) and point
every computer at the same one. It then holds your filaments, spools and calibration log for all of
them.

- A filament changed on one computer appears on the others.
- If the same filament was changed on two computers, the app says so under the top bar; **Choose…**
  shows both versions side by side so you can keep one.
- A filament deleted on one computer is deleted on the others.

Every computer needs the same version of the app. If Creality Print's **Sync user presets** is on as
well, turn it off so the two don't undo each other.

## Working alongside the slicer

Both can be open at once. The one rule: **the slicer reads its presets only when it starts.**

- After creating, editing, renaming or deleting a preset here, restart the slicer to see it.
- Don't edit the same preset in both at the same time: whichever saves last wins.
- Keep the slicer set to the same printer as this app. Filaments belong to one printer model: with
  e.g. a K2 Plus chosen in the slicer, filaments for a K2 Pro don't show up there and syncing the CFS
  picks others. The app shows a warning when the two differ; it goes away when you fix either one.
- Everything that only talks to the printer (slots, the printer's list, spools) can be done with
  the slicer open.

## Backups

Every change to a preset, the printer's list or your spools is backed up first, in a folder named
after the date, time and what was done. Click the version number (ⓘ) in the top bar to see where
the backup folder is on your computer. To undo a change, copy the files from its backup folder back.

## When something looks wrong

| You see | Try this |
|---|---|
| "The printer didn't answer" | Check the address in Settings and that the printer is on, then ⟳ Refresh. |
| Printer actions are greyed out | Hover to see why: no address, no printer access yet, or the printer is printing. |
| A new or renamed preset doesn't show in the slicer | Restart the slicer. |
| A deleted or renamed preset comes back | The slicer had it open and saved it, or the cloud copy wasn't deleted. Delete it again with the slicer closed, with the cloud tick on. |
| "printer holds 2 copies" | **Remove duplicates…** under the top bar, or **Keep one copy** on the filament. |
| "looks like an accidental copy" | A `- Copy(1)` preset, usually made by mistake in the slicer. Delete it or rename it. |
| A slot shows an old name | Set the slot again with **Edit** in the CFS panel. |
| "⚠ N filaments gone from the printer…" under the top bar | A firmware update replaced the printer's list and brands with the factory ones. Click it and choose **Put them back**: they come back under their own brands and old ids, so loose CFS slots bind again. **Forget them** if you removed them on purpose. |

Found a bug? Open an issue on [GitHub](https://github.com/OddmarDam/filament-manager/issues).
