// No console window behind the app on Windows.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
mod about;
mod access;
mod app;
mod backup;
mod new_filament;
mod printer_db;
mod printer_record;
mod wizard;
mod import;
mod calibrate;
mod orca;
mod inventory;
mod printer_tidy;
mod ui_extra;
mod settings;
mod settings_ui;
mod shared;
mod preset_sync;
mod calibration;
mod compare;
mod cal_ui;
mod cloud;
mod cp_store;
mod demo;
mod model;
mod printer;
mod sim;
mod slot_edit;
mod spoolman;
mod theme;
mod ui_util;
mod updater;
mod watch;

/// Small command line for scripted changes; with no arguments the window opens.
///   filament-manager push   "<preset>"            add/update it on the printer's list
///   filament-manager delete "<preset>" [--printer] delete the slicer preset (backup first)
///   filament-manager set    "<preset>" key=value… set single values in a user preset
///   filament-manager standalone "<preset>"        give an OrcaSlicer preset its own id for the CFS sync
///   filament-manager update                        install the latest release, if newer
///   filament-manager missing                       list filaments this app added that the printer lost
///   filament-manager restore                       put those back (after a firmware update)
/// They work on the slicer chosen in the app; add --orca or --creality to pick one.
fn cli(args: &[String]) -> anyhow::Result<()> {
    if args[0] == "update" {
        return match updater::check()? {
            None => {
                println!("{} is the latest version.", updater::CURRENT);
                Ok(())
            }
            Some(u) => {
                println!("Installing {} …", u.version);
                let exe = updater::install(&u)?;
                println!("Updated {} to {}.", exe.display(), u.version);
                Ok(())
            }
        };
    }
    let settings = settings::Settings::load();
    let host = settings.host;
    anyhow::ensure!(!host.is_empty(), "no printer address: set it in the app or with K2_HOST");
    let slicer = if args.iter().any(|a| a == "--orca") {
        cp_store::Slicer::Orca
    } else if args.iter().any(|a| a == "--creality") {
        cp_store::Slicer::CrealityPrint
    } else {
        settings.slicer
    };
    let args: Vec<String> = args.iter().filter(|a| *a != "--orca" && *a != "--creality").cloned().collect();
    let args = &args[..];
    let store = slicer.load()?;
    if args[0] == "missing" || args[0] == "restore" {
        // Filaments this app put on the printer that its list lost (a firmware update resets it).
        let snap = printer::fetch(&host)?;
        printer_record::seed(&host, &snap, |n| store.user.iter().find(|u| u.name == n || slot_edit::display_name(&u.name) == n).map(|u| u.name.clone()));
        let gone = printer_record::missing(&host, &snap);
        if gone.is_empty() {
            println!("Nothing missing: every filament this app put on the printer is still on its list.");
        } else if args[0] == "missing" {
            for a in &gone {
                println!("{} (preset \"{}\")", a.name, a.preset);
            }
        } else {
            println!("{}", printer_db::restore(&host, &store, &gone)?);
        }
        return Ok(());
    }
    let name = args.get(1).ok_or_else(|| anyhow::anyhow!("missing preset name"))?;
    match args[0].as_str() {
        "push" => {
            let p = store.find(name).ok_or_else(|| anyhow::anyhow!("no preset {name}"))?;
            let color = cp_store::first_str(store.resolve(p).get("default_filament_colour")).filter(|c| c.len() == 7).unwrap_or("#000000".into());
            println!("{}", printer_db::add_filament(&host, &store, name, &slot_edit::display_name(name), &color)?);
        }
        "delete" => {
            let b = new_filament::delete(&store, name)?;
            println!("Deleted preset \"{name}\"; backup in {}", b.display());
            if args.iter().any(|a| a == "--printer") {
                let snap = printer::fetch(&host)?;
                // `store` was read before the delete, so its row still has the printer's entries.
                let nozzle = model::nozzle_of(&settings.machine).unwrap_or_else(|| "0.4".into());
                let rows = model::build(&model::Inputs { store: &store, cloud: None, printer: Some(&snap), nozzle: &nozzle });
                let row = rows.iter().find(|r| r.local.is_some_and(|i| store.user[i].name == *name));
                let names: std::collections::BTreeSet<String> =
                    row.map(|r| model::printer_entries(&snap, r).iter().map(|m| m.name.clone()).collect()).unwrap_or_default();
                println!("{}", printer_db::clean_list(&host, &names.into_iter().collect::<Vec<_>>(), &[])?);
            }
        }
        "standalone" => {
            anyhow::ensure!(!watch::slicer_running(slicer), "close {} first", slicer.name());
            println!("Wrote {}", new_filament::make_standalone(&store, name)?.display());
        }
        "set" => {
            let kv: Vec<(&str, &str)> = args[2..].iter().filter_map(|a| a.split_once('=')).collect();
            if kv.is_empty() {
                anyhow::bail!("give key=value pairs");
            }
            let b = new_filament::set_values(&store, name, &kv)?;
            println!("Updated \"{name}\": {kv:?}; backup in {}", b.display());
        }
        other => anyhow::bail!("unknown command {other}"),
    }
    Ok(())
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if demo::out_dir().is_some() {
        if let Err(e) = demo::prepare() {
            eprintln!("screenshots: {e:#}");
            demo::cleanup();
            std::process::exit(1);
        }
    }
    shared::set_folder(&settings::Settings::load().data_folder);
    if !args.is_empty() {
        if let Err(e) = cli(&args) {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(concat!("Filament Manager ", env!("CARGO_PKG_VERSION")))
            .with_app_id("filament-manager")
            .with_inner_size([1600.0, 900.0])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")).expect("embedded icon is a valid PNG"),
            ),
        ..Default::default()
    };
    // egui-wgpu asks wgpu for its OpenGL backend as well as DX12/Vulkan. On Windows that makes
    // wgpu create a WGL context at startup just to list OpenGL adapters, which loads the GPU
    // vendor's OpenGL driver even though DX12 ends up drawing. Old Intel drivers crash inside
    // it (ig9icd64.dll, issue #1), so leave OpenGL out unless WGPU_BACKEND asks for it.
    #[cfg(windows)]
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        use eframe::wgpu::Backends;
        setup.instance_descriptor.backends = Backends::from_env().unwrap_or(Backends::DX12 | Backends::VULKAN);
    }
    eframe::run_native("Filament Manager", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
