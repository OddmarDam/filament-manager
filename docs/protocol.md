# How Creality Print, the cloud and the K2 Pro share filaments

Found on 2026-11-28 with Creality Print 7.3 (flatpak), K2 Pro firmware with CFS 1.5.3, and the
CrealityPrint source at commit 9c930d8.

## The flow

```
Creality Print user preset ──upload──▶ Creality cloud ──download──▶ printer material DB ◀── CFS slot (by name)
  user/<uid>/filament/*.json             profile/user/*                usrMaterial/<uid>/<cloud id>
  .info setting_id = cloud id
```

- Creality Print never writes filaments to the printer directly. The printer is bound to the
  same cloud account and downloads user presets from there itself.
- The printer **only appends**. Each download of a preset adds another entry
  (`usrMaterial/<uid>/<id>`, `<id>-1`, …), and entries for presets deleted in the cloud stay.
  On 2026-11-28 it held 43 user entries for 9 cloud presets.
- A CFS slot refers to a material by **name**, plus the Creality base id in `rfid`
  (`00001` = Generic PLA). The CFS reads only Creality's own RFID tags, so third-party spools
  (Anycubic, Elegoo, …) always need the slot set by hand.

## Printer websocket `ws://<host>:9999` (JSON text frames)

| Request | Reply key | Notes |
|---|---|---|
| `{"method":"get","params":{"reqMaterials":1}}` | `retMaterials[]` | `{base:{id,brand,name,meterialType,minTemp,maxTemp,…}, kvParam:{…all slicer keys…}, userMaterial?:"/mnt/UDISK/creality/userdata/box/usrMaterial/<uid>/<id>[-n]"}` |
| `{"method":"get","params":{"boxsInfo":1}}` | `boxsInfo` | `materialBoxs[]`: `type` 0 = CFS, 1 = external spool; `materials[]` = slots |
| `{"method":"get","params":{"boxConfig":1}}` | `boxConfig` | `autoRefill`, `cAutoFeed`, … |
| `{"method":"set","params":{"modifyMaterial":{boxId,id,rfid,type,vendor,name,color,minTemp,maxTemp,pressure}}}` | | Set slot `id` (0–3 = A–D) of `boxId`. `color` is `#0rrggbb` (an extra `0` after `#`). Clear a slot with empty strings and 0. |
| | | The printer resolves the slot by **name**: a name missing from its material DB is stored with `rfid` `0` and an empty type in `same_material`, whatever `rfid` was sent. Creality Print still maps such a slot by type and colour (cube test, slot B, 2026-11-28). |
| | | `vendor` must be a brand the material DB has. The stock list here has only `Creality` and `Generic`, with no third-party brands. Any other vendor is stored, and `boxsInfo` reads it back, but the slot is unbound the same way: `rfid` becomes `0`, and `same_material` shows `['0', '<colour>', ['T1C'], '']`. The touchscreen's brand menu still offers only Creality/Generic. Writing `Generic` back restores the slot fully. Tested on slot C while a print ran from slots B/D, which was not disturbed (2026-11-29). So a third-party spool keeps `Generic` as its vendor and has its real name in `name`. k2-custom-filament-brands (github.com/biycash, tested on a K2 Pro) adds own brands by giving a `material_database.json` entry that brand and listing it in `material_option.json` (see below); the brand then shows on the touchscreen. The app's printer list does the same (on by default; "Own brands on the printer" in Printer access turns it off). Tested 2026-12-01: slots set to an own-brand entry keep it bound (`same_material` shows its id, e.g. `['095001', '0010101', ['T1C'], 'PLA']`), the touchscreen's brand menu shows the brands, and black slots of different brands get separate refill groups. |
| `{"method":"set","params":{"refreshBox":{boxId,materialId}}}` | | Re-read the RFID |

The printer also pushes a large status object about once a second; ignore what you didn't ask for.
No websocket call exists for adding or deleting material DB entries.

## Cloud `https://api.crealitycloud.com` (POST JSON)

Headers: `__CXY_UID_`, `__CXY_TOKEN_` (from `Creality.conf` → `cloud`), `__CXY_APP_ID_: creality_model`,
`__CXY_PLATFORM_: 11`, `__CXY_BRAND_: creality`, `__CXY_APP_CH_: creality`, `__CXY_OS_VER_: linux`,
`__CXY_DUID_: xxxmac` (Creality Print sends this fixed value on Linux), `__CXY_APP_VER_`, `__CXY_REQUESTID_` (uuid).
Response `{"code":0,"result":…}`; code 4 = token expired.

| Path | Body | |
|---|---|---|
| `/api/cxy/v2/slice/profile/user/list` | `{"version":""}` | `result.list[]`: `{id,type:"materia"\|"sync_data",lastModifyTime,nozzleDiameter[],printerIntName,version,zipUrl}` |
| `/api/cxy/v2/slice/profile/user/deleteProfile` | `{"id":"<setting id>"}` | |
| `/api/cxy/v2/slice/profile/user/preUploadProfile` | `{"md5","type"}` | returns `id` + OSS upload policy; then multipart POST of the file to `uploadPolicy.Host` |
| `/api/cxy/v2/slice/profile/user/editProfile` | | update an existing id |

## Printer files (root SSH)

Turn on root access on the printer's screen and install an SSH key for `root` in
`/etc/dropbear/authorized_keys` (the printer runs Dropbear, which ignores `~/.ssh/authorized_keys`).

`/mnt/UDISK/creality/userdata/box/`:
- `material_database.json`: the material list, a stored copy of a cloud API reply (`result.list`). Read at startup by
  master-server, app-server, display-server, web-server and Monitor (`/etc/init.d/app`); after editing, run
  `/etc/init.d/app restart` (Klipper and Moonraker keep running). Factory copy: `/etc/sysConfig/defData/material/material_database.json`.
- `material_option.json`: the touchscreen's brand → type → name menus, `{"<brand>": {"<meterialType>": "<name>\n<name>"}}`. A brand only shows when it is listed here and has entries with that `base.brand` in `material_database.json`. Unless "Own brands on the printer" is off, the app lists the filaments it adds under their own brand (the preset's `filament_vendor`) and gives entries with an own brand ids from 95001 up (Creality's go to the 29000s; k2-custom-filament-brands uses 90001 up).
- `usrMaterial/userMaterial.json` + `usrMaterial/<uid>/<cloud id>[-n]`: downloaded user presets.
- An entry with a `userMaterial` path makes Creality Print check the cloud login for that slot (LoginTip.cpp);
  entries without one work logged out.

`tools/clean_printer_db.py` builds a cleaned list from a copy of the file: one entry per filament, cloud paths
removed, optionally one filament added. The app's Printer "Add"/"Update" and Preset "Delete" use the same format.

Network intrusion prevention (e.g. UniFi IPS signature 2003068, "ET SCAN Potential SSH Scan") can block
port 22 for minutes after a burst of SSH connections. The app reuses one SSH connection to avoid that.

## Creality Print and preset files

With "sync user presets" off (Preferences), Creality Print only writes a user preset when you save it
there; `save_user_presets` runs from the cloud sync. Writing preset files while it runs is therefore safe;
they show up after a restart. Logged out, it reads presets from `user/default/` instead of `user/<uid>/`.

Deleting a preset's file is not enough: Creality Print downloads the cloud copy again at its next
sync. The app's Delete therefore also calls `deleteProfile` with the `.info` `setting_id` (tested
2026-12-01: the cloud list dropped the preset, and it stayed gone after Creality Print synced).
With Creality Print open during the delete, the preset also stayed gone after it was closed,
restarted and synced; it keeps showing it until the restart. (Saving a preset again in Creality
Print can make a copy named "<name>(1)" with its own cloud id.)

Edits need the `.info` touched too (tested 2026-12-01 on eSun Pla-Basic's cost). At startup,
Creality Print compares each preset's `.info` `updated_time` with the cloud copy: when the cloud
is newer, it downloads it **over** the local file, so an edit that left `.info` alone was silently
reverted (141 back to 140). With `sync_info = update` and `updated_time` = now, it uploaded the
edited file instead (cloud time changed, flag cleared, file kept). The app now does that for every
preset it edits or writes, and a replaced preset keeps its `setting_id`.

No outside trigger can make a running Creality Print reload its presets (source read 2026-12-01:
`HttpServer.cpp`, `SyncUserPresets.cpp`, `GUI_App.cpp`). Its local web server (port 13666) only
serves files, a proxy, camera streams and the login callback. `start_sync_user_preset` (download
from the cloud, then `reloadPresetsInUiThread`) runs only at startup, at login and when "sync user
presets" is switched on. While running, the sync thread uploads changes from its in-memory presets
every 100 ms and never re-reads the files. Toggling the sync setting does sync again, but it saves
its in-memory presets back afterwards, which could overwrite a file the app just edited. A restart
is the safe way.

While the app is open it checks the slicer's user preset folders every 2 s (change time and size),
compares changed files with the loaded presets, and offers a reload. It also shows when the slicer
is running (`/proc` on Linux, `tasklist` on Windows).

## Observations without the cloud

- A cloud delete did not remove the printer's entry (watched for 15 minutes), and a newly uploaded
  preset had not reached the printer after 24 minutes: the printer syncs with the cloud only now and then.
- A printer without internet keeps its material file as it is, so a cleaned list stays clean.
