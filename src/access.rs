//! Printer access: the app's own SSH key, installed on the printer with the root password once.
//!
//! The printer list and Tidy run the system `ssh` client with `BatchMode=yes`, which never asks
//! for a password, so they need a key the printer accepts. Most users only have root turned on
//! (a password login), so this window logs in once with that password over a built-in SSH
//! client, adds the app's public key to `/etc/dropbear/authorized_keys` and checks the key works.
//! The password is used for that one connection and never stored.

use crate::printer_db::ssh;
use anyhow::{Context, Result, anyhow};
use eframe::egui::{self, Color32, RichText};
use russh::keys::ssh_key::{LineEnding, PrivateKey, private::Ed25519Keypair, private::KeypairData};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const RED: Color32 = Color32::from_rgb(0xd9, 0x53, 0x4f);
const GREEN: Color32 = Color32::from_rgb(0x3c, 0x9a, 0x50);
/// Dropbear on the K2 reads this file, not `~/.ssh/authorized_keys`.
const AUTHORIZED_KEYS: &str = "/etc/dropbear/authorized_keys";

/// The app's private key, next to settings.json. `ssh()` passes it with `-i` when it exists.
pub fn key_path() -> Option<PathBuf> {
    let d = directories::ProjectDirs::from("", "", "filament-manager")?;
    Some(d.config_dir().join("printer_key"))
}

/// Loads the app's key, creating it (ed25519) the first time. Returns the public key line.
fn ensure_key() -> Result<String> {
    let path = key_path().ok_or_else(|| anyhow!("no settings folder"))?;
    let key = if path.exists() {
        PrivateKey::read_openssh_file(&path).with_context(|| format!("reading {}", path.display()))?
    } else {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| anyhow!("random seed: {e}"))?;
        let key = PrivateKey::new(KeypairData::from(Ed25519Keypair::from_seed(&seed)), "filament-manager")?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        write_private(&path, key.to_openssh(LineEnding::LF)?.as_bytes())?;
        std::fs::write(path.with_extension("pub"), key.public_key().to_openssh()? + "\n")?;
        key
    };
    Ok(key.public_key().to_openssh()?)
}

/// OpenSSH refuses a private key other users can read.
fn write_private(path: &std::path::Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    // On Windows the file inherits %APPDATA%'s permissions (you, SYSTEM, Administrators),
    // which Windows' OpenSSH accepts.
    o.open(path).with_context(|| format!("creating {}", path.display()))?.write_all(data)?;
    Ok(())
}

struct Client {
    host: String,
    port: u16,
}

impl russh::client::Handler for Client {
    type Error = anyhow::Error;

    /// Accepts a printer seen for the first time (like `StrictHostKeyChecking=accept-new`), but
    /// not one whose key differs from known_hosts: the password must not go to another machine.
    async fn check_server_key(&mut self, key: &russh::keys::PublicKeyOrCertificate) -> Result<bool> {
        let russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } = key else { return Ok(false) };
        match russh::keys::check_known_hosts(&self.host, self.port, key) {
            Err(russh::keys::Error::KeyChanged { .. }) => Err(anyhow!(
                "the printer's host key differs from the one in known_hosts. After a firmware update \
                 that is expected: press \"Forget old host key\" and try again. Otherwise another device \
                 may be answering at this address."
            )),
            _ => Ok(true),
        }
    }
}

/// Logs in as root with `password` and adds the app's public key to the printer.
pub fn install_key(host: &str, password: &str) -> Result<String> {
    let public = ensure_key()?;
    push_key(host, 22, password, &public)?;
    test(host).map(|m| format!("Key installed. {m}"))
}

/// One password login over the built-in SSH client that appends `public` to authorized_keys.
fn push_key(host: &str, port: u16, password: &str, public: &str) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        let config = Arc::new(russh::client::Config { inactivity_timeout: Some(Duration::from_secs(20)), ..Default::default() });
        let connect = russh::client::connect(config, (host, port), Client { host: host.to_string(), port });
        let mut s = tokio::time::timeout(Duration::from_secs(10), connect)
            .await
            .map_err(|_| anyhow!("no answer from {host} on port {port}: is root access on, and is the address right?"))?
            .map_err(|e| anyhow!("connecting to {host}: {e:#}"))?;
        if !s.authenticate_password("root", password).await?.success() {
            return Err(anyhow!("the printer refused the password"));
        }
        let cmd = format!(
            "mkdir -p /etc/dropbear && touch {f} && chmod 600 {f} && (grep -qxF '{k}' {f} || echo '{k}' >> {f})",
            f = AUTHORIZED_KEYS,
            k = public.trim()
        );
        let mut ch = s.channel_open_session().await?;
        ch.exec(true, cmd).await?;
        let (mut code, mut err) = (None, Vec::new());
        while let Some(msg) = ch.wait().await {
            match msg {
                russh::ChannelMsg::ExtendedData { data, .. } => err.extend_from_slice(&data),
                russh::ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                _ => {}
            }
        }
        let _ = s.disconnect(russh::Disconnect::ByApplication, "", "en").await;
        if code != Some(0) {
            return Err(anyhow!("adding the key failed: {}", String::from_utf8_lossy(&err).trim()));
        }
        Ok(())
    })
}

/// Runs a harmless command with the system ssh client, exactly as the printer list does.
pub fn test(host: &str) -> Result<String> {
    let out = ssh(host, "echo ok; df -h /mnt/UDISK | tail -1", None)?;
    let free = out.lines().nth(1).and_then(|l| l.split_whitespace().nth(3)).unwrap_or("?");
    Ok(format!("Connected as root; {free} free on the printer."))
}

/// Removes the printer's old host key from known_hosts (after a firmware update or reset).
pub fn forget_host(host: &str) -> Result<String> {
    let mut c = std::process::Command::new("ssh-keygen");
    c.args(["-R", host]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let out = c.output().context("running ssh-keygen")?;
    if !out.status.success() {
        return Err(anyhow!("ssh-keygen -R {host}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(format!("Forgot the old host key for {host}. Test the connection again."))
}

/// The "Printer access" window.
pub struct Access {
    password: String,
    rx: Option<Receiver<Result<String>>>,
    result: Option<Result<String, String>>,
}

impl Access {
    pub fn new() -> Self {
        Access { password: String::new(), rx: None, result: None }
    }

    fn run(&mut self, f: impl FnOnce() -> Result<String> + Send + 'static) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        self.result = None;
        self.rx = Some(rx);
    }

    /// Returns true when the "Own brands" checkbox was changed.
    pub fn show(&mut self, ctx: &egui::Context, host: &str, open: &mut bool, own_brands: &mut bool) -> bool {
        let mut brands_changed = false;
        if let Some(rx) = &self.rx {
            if let Ok(r) = rx.try_recv() {
                self.rx = None;
                self.result = Some(r.map_err(|e| format!("{e:#}")));
            } else {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
        }
        let busy = self.rx.is_some();
        let host = host.trim().to_string();
        let has_key = key_path().is_some_and(|p| p.exists());
        egui::Window::new("Printer access").open(open).collapsible(false).default_width(540.0).show(ctx, |ui| {
            ui.label(
                "The printer list and Tidy log in to the printer as root over SSH. The filament list and \
                 the CFS slots don't need this: they use the printer's own network API.",
            );
            ui.add_space(6.0);
            ui.label(RichText::new("1. Turn on root access").strong());
            ui.label(
                "On the printer's touchscreen, open Settings and turn on root access. The printer asks you \
                 to confirm and then shows the root login and its password.",
            );
            ui.add_space(6.0);
            ui.label(RichText::new("2. Install the app's key").strong());
            ui.label(
                "Type the root password here. The app logs in once with it and adds its own SSH key to the \
                 printer; after that it uses the key. The password is not saved.",
            );
            ui.horizontal(|ui| {
                ui.label("Root password");
                let r = ui.add(egui::TextEdit::singleline(&mut self.password).password(true).desired_width(180.0));
                let blocked = [(busy, "Working…"), (host.is_empty(), "Enter the printer's address in the top bar first."), (self.password.is_empty(), "Type the root password first.")];
                let go = crate::ui_util::gated(ui, &blocked, egui::Button::new("Install key"));
                if go.clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !busy && !self.password.is_empty()) {
                    let (h, pw) = (host.clone(), std::mem::take(&mut self.password));
                    self.run(move || install_key(&h, &pw));
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new("3. Test the connection").strong());
            ui.horizontal(|ui| {
                let blocked = [(busy, "Working…"), (host.is_empty(), "Enter the printer's address in the top bar first.")];
                if crate::ui_util::gated(ui, &blocked, egui::Button::new("Test connection")).clicked() {
                    let h = host.clone();
                    self.run(move || test(&h));
                }
                if busy {
                    ui.spinner();
                }
                if host.is_empty() {
                    ui.colored_label(RED, "Enter the printer's address in the toolbar first.");
                } else {
                    ui.weak(format!("root@{host}"));
                }
            });
            match &self.result {
                Some(Ok(m)) => {
                    ui.colored_label(GREEN, m);
                }
                Some(Err(e)) => {
                    ui.colored_label(RED, e);
                    let changed = e.contains("IDENTIFICATION HAS CHANGED") || e.contains("host key differs") || e.contains("Host key verification failed");
                    if changed && crate::ui_util::gated(ui, &[(busy, "Working…")], egui::Button::new("Forget old host key")).clicked() {
                        let h = host.clone();
                        self.run(move || forget_host(&h));
                    }
                }
                None => {}
            }
            ui.separator();
            brands_changed = ui
                .checkbox(own_brands, "Own brands on the printer")
                .on_hover_text(
                    "Filaments added to the printer's list keep their brand (e.g. Anycubic) on the touchscreen, \
                     and filaments of different brands are not used to refill each other. Off: they go in as \
                     Generic, like Creality Print does.",
                )
                .changed();
            ui.separator();
            egui::CollapsingHeader::new("Details").id_salt("access-details").show(ui, |ui| {
                if let Some(p) = key_path() {
                    ui.small(format!("App key: {}{}", p.display(), if has_key { "" } else { " (made on first install)" }));
                }
                ui.small(format!("Installed in {AUTHORIZED_KEYS} on the printer. Your own key in ~/.ssh works too."));
                ui.small(
                    "\"Connection refused\" or a timeout: root access is off, the address is wrong, or the \
                     network blocks port 22 (intrusion prevention can block repeated SSH logins for a while).",
                );
                ui.small("\"Permission denied\": no key the printer accepts yet; install the app's key above.");
                ui.small("After a firmware update the key may be gone again; install it once more.");
            });
        });
        brands_changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::server::{self, Auth, Msg, Session};
    use russh::{Channel, ChannelId};
    use std::sync::Mutex;

    /// A stand-in printer: accepts root/"pw" and records the command it is asked to run.
    #[derive(Clone)]
    struct Printer(Arc<Mutex<Vec<String>>>);

    impl server::Handler for Printer {
        type Error = anyhow::Error;
        async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth> {
            Ok(if user == "root" && password == "pw" { Auth::Accept } else { Auth::reject() })
        }
        async fn channel_open_session(&mut self, _c: Channel<Msg>, reply: server::ChannelOpenHandle, _s: &mut Session) -> Result<()> {
            reply.accept().await;
            Ok(())
        }
        async fn exec_request(&mut self, ch: ChannelId, data: &[u8], s: &mut Session) -> Result<()> {
            self.0.lock().unwrap().push(String::from_utf8_lossy(data).into());
            s.channel_success(ch)?;
            s.exit_status_request(ch, 0)?;
            s.eof(ch)?;
            s.close(ch)?;
            Ok(())
        }
    }

    #[test]
    fn password_login_installs_key() {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let host_key = PrivateKey::new(KeypairData::from(Ed25519Keypair::from_seed(&[7; 32])), "").unwrap();
        let config = Arc::new(server::Config {
            keys: vec![host_key],
            auth_rejection_time: Duration::from_millis(10),
            ..Default::default()
        });
        let listener = rt.block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        let printer = Printer(seen.clone());
        rt.spawn(async move {
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let (cfg, h) = (config.clone(), printer.clone());
                tokio::spawn(async move {
                    if let Ok(s) = server::run_stream(cfg, sock, h).await {
                        let _ = s.await;
                    }
                });
            }
        });
        let public = "ssh-ed25519 AAAATEST filament-manager";

        let wrong = push_key("127.0.0.1", port, "nope", public).unwrap_err();
        assert!(format!("{wrong:#}").contains("refused the password"), "{wrong:#}");
        assert!(seen.lock().unwrap().is_empty());

        push_key("127.0.0.1", port, "pw", public).unwrap();
        let cmds = seen.lock().unwrap();
        assert_eq!(cmds.len(), 1);
        assert!(cmds[0].contains(AUTHORIZED_KEYS) && cmds[0].contains("grep -qxF 'ssh-ed25519 AAAATEST filament-manager'"), "{}", cmds[0]);
    }
}
