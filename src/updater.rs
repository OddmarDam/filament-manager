//! Update check and self-update from the GitHub releases.
//!
//! The check asks GitHub for the latest published release (drafts and pre-releases are never
//! offered). Installing downloads this platform's package, checks it against the release's
//! `.sha256` file and its signature, takes the program out of it and replaces the running
//! executable in place.
//!
//! The signature (`<package>.sig`, OpenSSH's `ssh-keygen -Y sign` format) is made with a release
//! key that is kept off GitHub (see `tools/sign-release.sh`). The `.sha256` only shows the download
//! isn't broken, since it comes from the same place; the signature shows the release was signed
//! with that key, so a release put on GitHub by anyone else is never installed.
//! Only the program is replaced: the icons are built into it, and the README, licences and
//! assets beside it don't change between versions in a way the app depends on.

use anyhow::{Context, Result, anyhow, bail};
use eframe::egui::{self, Color32, RichText};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const REPO: &str = "OddmarDam/filament-manager";
/// The public half of the release signing key.
const RELEASE_KEY: &str = include_str!("../assets/release-signing.pub");
/// `ssh-keygen -Y sign -n` namespace, so a signature made for something else doesn't count.
pub const SIG_NAMESPACE: &str = "filament-manager-release";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const RED: Color32 = Color32::from_rgb(0xd9, 0x53, 0x4f);
const GREEN: Color32 = Color32::from_rgb(0x3c, 0x9a, 0x50);

#[cfg(windows)]
const PLATFORM: &str = "windows-x86_64";
#[cfg(not(windows))]
const PLATFORM: &str = "linux-x86_64";
#[cfg(windows)]
const EXT: &str = "zip";
#[cfg(not(windows))]
const EXT: &str = "tar.gz";
#[cfg(windows)]
const EXE: &str = "filament-manager.exe";
#[cfg(not(windows))]
const EXE: &str = "filament-manager";

#[derive(Debug, Clone)]
pub struct Update {
    pub version: String,
    /// (version, notes) of every release newer than this one, newest first.
    pub notes: Vec<(String, String)>,
    pub page: String,
    archive: String,
    checksum: String,
    signature: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// "v0.1.10" → (0, 1, 10). Anything else → None.
fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.trim().trim_start_matches('v').split('.').map(|p| p.parse::<u32>().ok());
    let v = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(v)
}

fn client(timeout: u64) -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout))
        .user_agent(concat!("filament-manager/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

/// The newest release, with the notes of every release since this version, if it is newer.
pub fn check() -> Result<Option<Update>> {
    newer(releases()?, CURRENT)
}

fn releases() -> Result<Vec<Release>> {
    let r: Vec<Release> = client(15)?
        .get(format!("https://api.github.com/repos/{REPO}/releases?per_page=30"))
        .header("Accept", "application/vnd.github+json")
        .send()?
        .error_for_status()
        .context("asking GitHub for the releases")?
        .json()?;
    Ok(r)
}

fn newer(releases: Vec<Release>, current: &str) -> Result<Option<Update>> {
    let current = parse_version(current).ok_or_else(|| anyhow!("unexpected version {current}"))?;
    // Published releases only; drafts and pre-releases are never offered.
    let mut newer: Vec<((u32, u32, u32), Release)> = releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| Some((parse_version(&r.tag_name)?, r)))
        .filter(|(v, _)| *v > current)
        .collect();
    newer.sort_by_key(|(v, _)| std::cmp::Reverse(*v));
    let Some((_, r)) = newer.first() else { return Ok(None) };
    let name = format!("filament-manager-{}-{PLATFORM}.{EXT}", r.tag_name);
    let url = |n: &str| r.assets.iter().find(|a| a.name == n).map(|a| a.browser_download_url.clone());
    let (Some(archive), Some(checksum)) = (url(&name), url(&format!("{name}.sha256"))) else {
        bail!("{} has no {name} download yet; try again later", r.tag_name);
    };
    let Some(signature) = url(&format!("{name}.sig")) else {
        bail!("{} isn't signed, so it can't be installed from here; download it from the release page if you trust it", r.tag_name);
    };
    let (version, page) = (r.tag_name.clone(), r.html_url.clone());
    let notes = newer.into_iter().map(|(_, r)| (r.tag_name, r.body.unwrap_or_default())).collect();
    Ok(Some(Update { version, notes, page, archive, checksum, signature }))
}

/// Draws GitHub release notes: headings, bullets and tables, with the Markdown marks taken out.
fn notes_ui(ui: &mut egui::Ui, md: &str) {
    for line in md.lines() {
        let t = line.trim_end();
        if t.trim().is_empty() {
            ui.add_space(4.0);
        } else if let Some(h) = t.strip_prefix('#') {
            ui.label(RichText::new(inline(h.trim_start_matches('#').trim())).strong());
        } else if t.starts_with('|') {
            let cells: Vec<String> = t.trim_matches('|').split('|').map(|c| inline(c.trim())).collect();
            if !cells.iter().all(|c| c.chars().all(|ch| ch == '-' || ch == ':')) {
                ui.label(cells.into_iter().filter(|c| !c.is_empty()).collect::<Vec<_>>().join(": "));
            }
        } else {
            let indent = t.len() - t.trim_start().len();
            let body = t.trim_start();
            match body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
                Some(item) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(8.0 + indent as f32 * 4.0);
                        ui.label(format!("•  {}", inline(item)));
                    });
                }
                None => {
                    ui.label(inline(body));
                }
            }
        }
    }
}

/// `**bold**`, `` `code` ``, `*em*` and `[text](url)` → plain text (release notes don't use a
/// literal `*`).
fn inline(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('[') {
        let tail = &rest[i..];
        let link = tail.find("](").and_then(|j| tail[j..].find(')').map(|k| (j, j + k)));
        match link {
            Some((j, k)) => {
                out.push_str(&rest[..i]);
                out.push_str(&tail[1..j]);
                rest = &tail[k + 1..];
            }
            None => {
                out.push_str(&rest[..=i]);
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out.replace(['*', '`'], "")
}

/// Why this copy can't update itself, if it can't.
pub fn cannot_install() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let s = exe.to_string_lossy();
    if s.contains("/target/") || s.contains("\\target\\") {
        return Some("This copy is built from source: update with git pull and cargo build.".into());
    }
    if managed_path(&s) {
        return Some("This copy was installed by a package manager: update it the same way (for a .deb, download the new one from the release page).".into());
    }
    None
}

/// Installed by a package manager (.deb, AUR, Flatpak, Snap): those own the file, and it isn't
/// writable anyway, so the package manager does the updating.
fn managed_path(exe: &str) -> bool {
    ["/usr/", "/app/", "/snap/"].iter().any(|p| exe.starts_with(p))
}

/// The Windows installer's entry in "Installed apps" (`AppId` in packaging/windows/filament-manager.iss).
#[cfg(windows)]
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{1f7fc273-262c-412b-94ca-3ed53628bcc0}_is1";

/// After a self-update of a copy put there by the installer, show the new version in "Installed
/// apps" (and to winget). Best effort: the program itself is already updated.
#[cfg(windows)]
fn note_installed_version(dir: &Path, version: &str) {
    use std::os::windows::process::CommandExt;
    if !dir.join("unins000.exe").exists() {
        return;
    }
    let v = version.trim_start_matches('v');
    let _ = std::process::Command::new("reg")
        .args(["add", UNINSTALL_KEY, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", v, "/f"])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output();
}

/// Checks an `ssh-keygen -Y sign` signature over `data` against `key` (an OpenSSH public key line).
fn verify_signature(key: &str, data: &[u8], sig_pem: &str) -> Result<()> {
    use russh::keys::ssh_key::{PublicKey, SshSig};
    let key = PublicKey::from_openssh(key.trim()).context("release key")?;
    let sig = SshSig::from_pem(sig_pem.trim()).context("reading the signature")?;
    key.verify(SIG_NAMESPACE, data, &sig).map_err(|_| anyhow!("the download isn't signed with the release key"))
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads, checks and installs `u`. Returns the path to start the new version from.
pub fn install(u: &Update) -> Result<PathBuf> {
    if let Some(why) = cannot_install() {
        bail!(why);
    }
    // Taken before the swap: on Linux the running file's /proc path turns into "(deleted)".
    let exe = std::env::current_exe()?.canonicalize()?;
    let c = client(300)?;
    let sums = c.get(&u.checksum).send()?.error_for_status()?.text()?;
    let want = sums.split_whitespace().next().unwrap_or("").to_lowercase();
    let archive = c.get(&u.archive).send()?.error_for_status()?.bytes().context("downloading the update")?;
    let got = sha256_hex(&archive);
    if want.len() != 64 || got != want {
        bail!("the download doesn't match its checksum (got {got}, expected {want}); nothing was changed");
    }
    let sig = c.get(&u.signature).send()?.error_for_status()?.text()?;
    verify_signature(RELEASE_KEY, &archive, &sig).context("nothing was changed")?;
    let program = extract(&archive)?;
    let dir = exe.parent().ok_or_else(|| anyhow!("no folder for {}", exe.display()))?;
    let tmp = dir.join(format!(".{EXE}.update"));
    write_program(&tmp, &program).with_context(|| {
        format!("can't write to {}; download the new version by hand from the release page", dir.display())
    })?;
    let swapped = self_replace::self_replace(&tmp).context("replacing the program");
    let _ = std::fs::remove_file(&tmp);
    swapped?;
    #[cfg(windows)]
    note_installed_version(dir, &u.version);
    Ok(exe)
}

fn write_program(path: &Path, data: &[u8]) -> Result<()> {
    std::fs::write(path, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// The program file from the package (`<folder>/filament-manager[.exe]`).
#[cfg(not(windows))]
fn extract(archive: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries()? {
        let mut e = entry?;
        let path = e.path()?.into_owned();
        if path.components().count() == 2 && path.file_name().is_some_and(|n| n == EXE) {
            let mut out = Vec::new();
            e.read_to_end(&mut out)?;
            return Ok(out);
        }
    }
    bail!("the package has no {EXE}")
}

#[cfg(windows)]
fn extract(archive: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive))?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let name = f.name()?.replace('\\', "/");
        let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
        if parts.len() == 2 && parts[1] == EXE {
            let mut out = Vec::new();
            f.read_to_end(&mut out)?;
            return Ok(out);
        }
    }
    bail!("the package has no {EXE}")
}

/// Starts the new version; the caller closes this one.
pub fn restart(exe: &Path) -> Result<()> {
    std::process::Command::new(exe).spawn().with_context(|| format!("starting {}", exe.display()))?;
    Ok(())
}

enum Msg {
    Checked(Result<Option<Update>>),
    Installed(Result<PathBuf>),
}

/// Update state and the "Updates" window.
pub struct Updater {
    pub available: Option<Update>,
    pub open: bool,
    rx: Option<Receiver<Msg>>,
    checked: bool,
    installing: bool,
    error: Option<String>,
    installed: Option<PathBuf>,
}

impl Updater {
    pub fn new(check_at_start: bool) -> Self {
        let mut u = Updater { available: None, open: false, rx: None, checked: false, installing: false, error: None, installed: None };
        if check_at_start {
            u.check();
        }
        u
    }

    pub fn check(&mut self) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Checked(check()));
        });
        self.error = None;
        self.rx = Some(rx);
    }

    fn install(&mut self, u: Update) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Installed(install(&u)));
        });
        self.error = None;
        self.installing = true;
        self.rx = Some(rx);
    }

    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.rx else { return };
        match rx.try_recv() {
            Ok(Msg::Checked(r)) => {
                self.rx = None;
                self.checked = true;
                match r {
                    Ok(u) => self.available = u,
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
            Ok(Msg::Installed(r)) => {
                self.rx = None;
                self.installing = false;
                match r {
                    Ok(p) => self.installed = Some(p),
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
            Err(_) => ctx.request_repaint_after(Duration::from_millis(150)),
        }
    }

    /// Draws the window when open. Returns true when the app should close (after a restart).
    pub fn show(&mut self, ctx: &egui::Context, check_at_start: &mut bool, settings_changed: &mut bool) -> bool {
        self.receive(ctx);
        if !self.open {
            return false;
        }
        let mut quit = false;
        let mut open = true;
        egui::Window::new("Updates").open(&mut open).collapsible(false).default_width(560.0).default_height(560.0).min_height(240.0).show(ctx, |ui| {
            ui.label(format!("This is version {CURRENT}."));
            ui.horizontal(|ui| {
                if crate::ui_util::gated(ui, &[(self.busy(), "Working…")], egui::Button::new("Check now")).clicked() {
                    self.check();
                }
                if self.busy() {
                    ui.spinner();
                    ui.label(if self.installing { "downloading and installing…" } else { "checking…" });
                }
                if ui.checkbox(check_at_start, "Check for updates at startup").changed() {
                    *settings_changed = true;
                }
            });
            if let Some(e) = &self.error {
                ui.colored_label(RED, e);
            }
            if let Some(exe) = self.installed.clone() {
                ui.colored_label(GREEN, "Update installed. Restart to use it.");
                if ui.button("Restart now").clicked() {
                    match restart(&exe) {
                        Ok(()) => quit = true,
                        Err(e) => self.error = Some(format!("{e:#}")),
                    }
                }
                return;
            }
            let Some(u) = self.available.clone() else {
                if self.checked && self.error.is_none() && !self.busy() {
                    ui.colored_label(GREEN, "You have the latest version.");
                }
                return;
            };
            ui.separator();
            ui.label(RichText::new(format!("{} is available", u.version)).strong().size(16.0));
            if u.notes.len() > 1 {
                ui.weak(format!("{} releases since yours; what changed in each:", u.notes.len()));
            }
            ui.horizontal(|ui| {
                let why = cannot_install();
                let blocked = [(why.is_some(), why.as_deref().unwrap_or("")), (self.busy(), "Working…")];
                if crate::ui_util::gated(ui, &blocked, egui::Button::new("Install and restart")).clicked() {
                    self.install(u.clone());
                }
                ui.hyperlink_to("Release page", &u.page);
            });
            ui.weak("Replaces the program file in its folder. Your settings, presets and inventory aren't touched.");
            ui.separator();
            // Fills the window, so the notes grow when the window is made taller.
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for (v, body) in &u.notes {
                    ui.add_space(4.0);
                    ui.label(RichText::new(v).strong().size(15.0));
                    notes_ui(ui, body);
                    ui.separator();
                }
            });
        });
        if !open {
            self.open = false;
        }
        quit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, assets: &[&str]) -> Release {
        Release {
            tag_name: tag.into(),
            html_url: format!("https://example/{tag}"),
            body: Some(format!("notes {tag}")),
            draft: false,
            prerelease: false,
            assets: assets.iter().map(|n| Asset { name: n.to_string(), browser_download_url: format!("https://dl/{n}") }).collect(),
        }
    }

    #[test]
    fn package_manager_copies_dont_update_themselves() {
        assert!(managed_path("/usr/bin/filament-manager"));
        assert!(managed_path("/app/bin/filament-manager"));
        assert!(!managed_path("/home/me/.local/opt/filament-manager/filament-manager"));
        assert!(!managed_path("C:\\Users\\me\\AppData\\Local\\Programs\\Filament Manager\\filament-manager.exe"));
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v0.1.10"), Some((0, 1, 10)));
        assert_eq!(parse_version("0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_version("v1.2"), None);
        assert_eq!(parse_version("v1.2.3-rc1"), None);
        assert!(parse_version("v0.1.10") > parse_version("v0.1.9"));
    }

    fn files(tag: &str) -> [String; 3] {
        let name = format!("filament-manager-{tag}-{PLATFORM}.{EXT}");
        [name.clone(), format!("{name}.sha256"), format!("{name}.sig")]
    }

    #[test]
    fn offers_the_newest_with_notes_since_this_version() {
        let [a, b, c] = files("v0.1.5");
        let mut draft = release("v0.2.0", &[&a, &b, &c]);
        draft.draft = true;
        let mut pre = release("v0.1.6", &[&a, &b, &c]);
        pre.prerelease = true;
        let list = vec![draft, pre, release("v0.1.4", &[]), release("v0.1.5", &[&a, &b, &c]), release("v0.1.3", &[]), release("v0.1.2", &[])];
        let u = newer(list, "0.1.3").unwrap().unwrap();
        assert_eq!(u.version, "v0.1.5");
        assert!(u.archive.ends_with(&a) && u.checksum.ends_with(&b) && u.signature.ends_with(&c));
        let versions: Vec<&str> = u.notes.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(versions, ["v0.1.5", "v0.1.4"]);
        assert_eq!(u.notes[1].1, "notes v0.1.4");
    }

    #[test]
    fn nothing_newer_or_no_download() {
        let [a, b, c] = files("v0.1.3");
        assert!(newer(vec![release("v0.1.3", &[&a, &b, &c]), release("v0.1.2", &[])], "0.1.3").unwrap().is_none());
        assert!(newer(vec![], "0.1.3").unwrap().is_none());
        let [a, b, _] = files("v0.1.4");
        assert!(newer(vec![release("v0.1.4", &[&a])], "0.1.3").is_err(), "no checksum file → don't offer it");
        let err = newer(vec![release("v0.1.4", &[&a, &b])], "0.1.3").unwrap_err();
        assert!(format!("{err}").contains("isn't signed"), "no signature → don't offer it");
    }

    /// Made with `ssh-keygen -Y sign -f k -n filament-manager-release msg` and a throwaway key.
    const TEST_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEsUKRApGm/jF6ZkGdS/ScfdTLh7Xs8T3aKPxOEqZySg test";
    const TEST_SIG: &str = "-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAgSxQpECkab+MXpmQZ1L9Jx91MuH
tezxPdoo/E4SpnJKAAAAAYZmlsYW1lbnQtbWFuYWdlci1yZWxlYXNlAAAAAAAAAAZzaGE1
MTIAAABTAAAAC3NzaC1lZDI1NTE5AAAAQELEDgnucmoni/jzUEyLh0r3OxpN8RWKZqhl53
B75ibV9Qq8ZxhjOyNYdJYN7Qf3bXv7UoFGWqL0SKwSjfjRvwU=
-----END SSH SIGNATURE-----
";

    #[test]
    fn accepts_ssh_keygen_signatures_from_the_right_key_only() {
        verify_signature(TEST_KEY, b"release archive bytes", TEST_SIG).unwrap();
        assert!(verify_signature(TEST_KEY, b"release archive bytez", TEST_SIG).is_err(), "changed file");
        assert!(verify_signature(RELEASE_KEY, b"release archive bytes", TEST_SIG).is_err(), "signed by another key");
        assert!(verify_signature(TEST_KEY, b"release archive bytes", "not a signature").is_err());
    }

    /// Signed with the real release key by `ssh-keygen -Y sign`, as tools/sign-release.sh does.
    const REAL_SIG: &str = "-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAguPfHgFfx+Wb5NbAhvOv6GL/iEg
X20Mc4s1rvy3gKWzgAAAAYZmlsYW1lbnQtbWFuYWdlci1yZWxlYXNlAAAAAAAAAAZzaGE1
MTIAAABTAAAAC3NzaC1lZDI1NTE5AAAAQPGLFh38988MMl0qUm8d8pseQvs7Dr7pUzq6OH
qzY3gzdrSw4W/FKDOWXZzoMe0h6uGgdLRKvwSoRn6JI2jBYQ4=
-----END SSH SIGNATURE-----
";

    #[test]
    fn release_key_checks_a_real_release_signature() {
        verify_signature(RELEASE_KEY, b"release archive bytes", REAL_SIG).unwrap();
    }

    #[test]
    fn release_key_is_an_ed25519_public_key() {
        let k = russh::keys::ssh_key::PublicKey::from_openssh(RELEASE_KEY.trim()).unwrap();
        assert_eq!(k.algorithm(), russh::keys::Algorithm::Ed25519);
    }

    #[test]
    fn markdown_to_plain() {
        assert_eq!(inline("**Printer access…** in the [README](https://x/y#z), `ssh -i`"), "Printer access… in the README, ssh -i");
        assert_eq!(inline("a [b] c"), "a [b] c");
        assert_eq!(inline("choose *More info → Run anyway*"), "choose More info → Run anyway");
    }

    #[test]
    fn checksum() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[cfg(not(windows))]
    #[test]
    fn extracts_the_program_from_a_release_tarball() {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        {
            let mut t = tar::Builder::new(&mut gz);
            for (path, data) in [("fm-v9/README.md", &b"readme"[..]), ("fm-v9/tools/filament-manager", b"wrong"), ("fm-v9/filament-manager", b"program")] {
                let mut h = tar::Header::new_gnu();
                h.set_size(data.len() as u64);
                h.set_mode(0o755);
                h.set_cksum();
                t.append_data(&mut h, path, data).unwrap();
            }
            t.finish().unwrap();
        }
        let archive = gz.finish().unwrap();
        assert_eq!(extract(&archive).unwrap(), b"program");
    }

    #[cfg(windows)]
    #[test]
    fn extracts_the_program_from_a_release_zip() {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for (path, data) in [("fm-v9/README.md", &b"readme"[..]), ("fm-v9/assets/filament-manager.exe", b"wrong"), ("fm-v9/filament-manager.exe", b"program")] {
                z.start_file(path, o).unwrap();
                z.write_all(data).unwrap();
            }
            z.finish().unwrap();
        }
        assert_eq!(extract(buf.get_ref()).unwrap(), b"program");
    }

    /// Live: what a v0.1.0 user would be offered today.
    #[test]
    #[ignore]
    fn live_releases_from_v010() {
        // Releases before the updater (v0.1.3 and older) aren't signed, so they give an error.
        match newer(releases().unwrap(), "0.1.0") {
            Ok(Some(u)) => println!("offer {} ({}), notes from {:?}", u.version, u.archive, u.notes.iter().map(|n| &n.0).collect::<Vec<_>>()),
            Ok(None) => println!("nothing newer"),
            Err(e) => println!("not offered: {e:#}"),
        }
    }
}
