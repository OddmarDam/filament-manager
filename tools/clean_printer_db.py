"""Build a cleaned printer material_database.json from a backup copy.
usage: clean_printer_db.py <copy of the box dir> <preset json to add> <out dir> [cloud ids to drop, comma-separated]
The added entry's name, vendor and colour are set below; adjust them for your filament."""
import json, sys, copy, collections, os
box, preset_path, out = sys.argv[1:4]
src = json.load(open(os.path.join(box, "material_database.json")))
lst = src["result"]["list"]
current = {x["path"].rsplit("/",1)[1].split("-")[0] for x in json.load(open(os.path.join(box, "usrMaterial/userMaterial.json")))}
DELETED = set(sys.argv[4].split(",")) if len(sys.argv) > 4 else set()  # cloud ids to drop as well
keep_ids = current - DELETED

def cid(m): return m["userMaterial"].rsplit("/",1)[1].split("-")[0]
system = [m for m in lst if not m.get("userMaterial")]
user = [m for m in lst if m.get("userMaterial")]

kept, dropped = [], collections.Counter()
seen = set()
for m in reversed(user):                         # prefer the newest copy (later in the list)
    i = cid(m)
    exists = os.path.exists(os.path.join(box, "usrMaterial", m["userMaterial"].split("usrMaterial/",1)[1]))
    if i in keep_ids and i not in seen and exists:
        seen.add(i)
        e = copy.deepcopy(m)
        e.pop("userMaterial")                    # no cloud path: Creality Print won't ask for a login
        kept.append(e)
    else:
        dropped[m["base"]["name"]] += 1
kept.reverse()

# Anycubic PLA Basic, built like the user entries: Generic PLA's kvParam keys, values from the preset.
generic = next(m for m in system if m["base"]["name"] == "Generic PLA")
template = next(m for m in kept if m["base"]["name"] == "Elegoo PLA")
p = json.load(open(preset_path))
def val(v): return ",".join(v) if isinstance(v, list) else str(v)
SKIP = {"compatible_printers", "compatible_printers_condition", "compatible_prints", "compatible_prints_condition", "inherits"}
kv = dict(generic["kvParam"])
changed = []
for k in kv:
    if k in p and k not in SKIP and val(p[k]) != kv[k]:
        changed.append((k, kv[k], val(p[k]))); kv[k] = val(p[k])
base = copy.deepcopy(template["base"])
num = lambda k, d: float(val(p.get(k, d)))
base.update({"name": "Anycubic PLA Basic", "brand": "Generic", "id": "00001", "meterialType": "PLA",
             "colors": ["#000000"], "density": num("filament_density", "1.24"),
             "minTemp": int(num("nozzle_temperature_range_low", "190")), "maxTemp": int(num("nozzle_temperature_range_high", "230"))})
anycubic = {k: copy.deepcopy(v) for k, v in template.items() if k not in ("base", "kvParam", "userMaterial")}
anycubic.update({"base": base, "kvParam": kv})

new = copy.deepcopy(src)
new["result"]["list"] = system + kept + [anycubic]
new["result"]["count"] = len(new["result"]["list"])
os.makedirs(out, exist_ok=True)
json.dump(new, open(os.path.join(out, "material_database.json"), "w"), ensure_ascii=False, indent=4)

print(f"before: {len(lst)} entries ({len(system)} Creality/Generic, {len(user)} user)")
print(f"after:  {new['result']['count']} entries ({len(system)} Creality/Generic, {len(kept)} user kept, 1 added)")
print("\nKEEP (cloud path removed):"); [print("  ", m["base"]["name"]) for m in kept]
print("\nDROP:"); [print(f"   {n} x{c}") for n, c in sorted(dropped.items())]
print("\nADD: Anycubic PLA Basic, black, base 00001 (Generic PLA), %d-%d C" % (base["minTemp"], base["maxTemp"]))
print("  differs from Generic PLA in %d settings, e.g.:" % len(changed))
for k, a, b in changed:
    if k in ("nozzle_temperature","nozzle_temperature_initial_layer","pressure_advance","enable_pressure_advance","filament_flow_ratio","filament_max_volumetric_speed","textured_plate_temp","hot_plate_temp","filament_vendor","filament_cost"):
        print(f"     {k}: {a} -> {b}")
