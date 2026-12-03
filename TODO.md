# To do

## Sync filaments between computers through the shared folder

Today only the spool inventory and calibration log go through the shared folder. Filaments
(slicer presets) reach another computer only through the Creality cloud, and only for Creality
Print with "Sync user presets" on. Many people don't use the cloud, and OrcaSlicer has no sync at
all. The app is about keeping your own presets, so it should keep them the same on every computer
itself.

- The shared folder gets `presets/creality-print/` and `presets/orcaslicer/` with the user filament
  presets.
- Each computer remembers the version it last synced of each preset (a hash), so it can tell who
  changed what:
  - changed only here: copy to the shared folder;
  - changed only in the shared folder: copy into this computer's slicer folder;
  - changed in both: overwrite nothing, show both and ask which one to keep;
  - deleted on one computer: delete on the others too (a deletion record in the folder), with a
    backup first as usual.
- Runs at startup, on Refresh and when the shared-folder watcher sees a change. The slicer still
  needs a restart to read new presets (the app already says so).
- Per computer, not shared: `.info` cloud ids and the Creality account folder (`user/<uid>`), so
  computers logged in differently, or not at all, work.
- The printer list is unaffected (the app writes it directly). The cloud becomes optional; if
  Creality Print's "Sync user presets" is on too, suggest turning it off so the two don't fight.
- Then reword the "Sync user presets is off" note: with a shared folder, filaments from other
  computers do show up.
