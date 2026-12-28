//! Avvio di PuTTY, mstsc e browser in finestre proprie. Le password non passano mai sulla riga di comando.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

use ims_remote_book::{
    confcons::Book,
    plan::{self, Kind},
};

use crate::{
    settings::{putty_caps, Settings},
    win,
};

/// Avvia la connessione e restituisce il messaggio per la barra di stato.
pub fn connect(book: &Book, i: usize, settings: &Settings, all_monitors: bool) -> Result<String, String> {
    let name = book.get(i, "Name");
    let protocol = plan::protocol(book, i);
    match plan::kind(protocol) {
        Some(Kind::Rdp) if settings.rdp_file => rdp_with_file(book, i, all_monitors),
        Some(Kind::Rdp) => rdp_direct(book, i, all_monitors),
        Some(Kind::Putty(_)) => {
            let started = putty(book, i, settings, None)?;
            Ok(format!("{name}: PuTTY avviato{}", started.note))
        }
        Some(Kind::Web(scheme)) => {
            let url = format!("{scheme}://{}/", plan::host_port(&plan::host(book, i)?, book.port(i)));
            win::open_url(&url).map_err(|e| e.to_string())?;
            Ok(format!("{name}: aperto nel browser"))
        }
        Some(Kind::Wsl) => {
            use std::os::windows::process::CommandExt;
            Command::new(system32("wsl.exe"))
                .args(plan::wsl_args(book, i)?)
                .creation_flags(0x10) // CREATE_NEW_CONSOLE
                .spawn()
                .map_err(|e| format!("La WSL non parte: {e}"))?;
            Ok(format!("{name}: WSL avviata"))
        }
        Some(Kind::RustDesk) => rustdesk(book, i, settings, false),
        None => Err(format!("Protocollo {protocol} non supportato")),
    }
}

/// I programmi nella cartella `plugin` accanto a imsRemoteBook, con il nome da mostrare.
pub fn plugins() -> Vec<(String, PathBuf)> {
    let dir = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("plugin")));
    let mut all: Vec<(String, PathBuf)> = dir
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe")))
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), p)))
        .collect();
    all.sort();
    all
}

/// Come PuTTYNG: il programma crea la sua finestra dentro quella indicata.
pub fn plugin(exe: &Path, pane: isize) -> Result<Child, String> {
    Command::new(exe).args(["-hwndparent", &pane.to_string()]).spawn().map_err(|e| format!("Il plugin non parte: {e}"))
}

fn system32(name: &str) -> PathBuf {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    PathBuf::from(root).join("System32").join(name)
}

pub fn wsl_path() -> PathBuf {
    system32("wsl.exe")
}

/// WSL per una scheda. Passa da conhost perché Windows Terminal non si può incorporare.
pub fn wsl(book: &Book, i: usize) -> Result<Child, String> {
    let args = plan::wsl_args(book, i)?;
    if !wsl_path().is_file() {
        return Err("La WSL non è installata su questo computer".into());
    }
    Command::new(system32("conhost.exe")).arg(wsl_path()).args(args).spawn().map_err(|e| format!("La WSL non parte: {e}"))
}

/// Eseguibile, link con la password e `ID@server` per comandare RustDesk.
pub fn rustdesk_command(book: &Book, i: usize, settings: &Settings, files: bool) -> Result<(PathBuf, String, String), String> {
    let password = book.password(i).map_err(|e| e.to_string())?;
    let (uri, target) = plan::rustdesk_uri(book, i, files, &password)?;
    let exe = settings.find_rustdesk().ok_or("RustDesk non trovato: installalo da rustdesk.com o indicalo dal menu Strumenti")?;
    Ok((exe, uri, target))
}

/// Apre RustDesk in una finestra sua, sulla sessione o sui file.
fn rustdesk(book: &Book, i: usize, settings: &Settings, files: bool) -> Result<String, String> {
    let (exe, uri, _) = rustdesk_command(book, i, settings, files)?;
    crate::rustdesk::open(exe, uri)?;
    Ok(format!("{}: comando inviato a RustDesk", book.get(i, "Name")))
}

/// Trasferimento file, con il programma adatto alla connessione.
pub fn transfer(book: &Book, i: usize, settings: &Settings) -> Result<String, String> {
    if plan::kind_of(book, i) == Some(Kind::RustDesk) { rustdesk(book, i, settings, true) } else { winscp(book, i, settings) }
}

/// Controlla che la chiave ci sia e che sia nel formato di PuTTY.
pub fn check_key(path: &str) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("Chiave SSH non leggibile ({path}): {e}"))?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if text.starts_with("PuTTY-User-Key-File-") {
        Ok(text)
    } else if text.starts_with("-----BEGIN") {
        Err("Questa chiave è in formato OpenSSH: aprila con PuTTYgen (Load) e salvala come .ppk (Save private key)".into())
    } else {
        Err("Questo file non è una chiave privata .ppk".into())
    }
}

/// Apre WinSCP già collegato al server.
pub fn winscp(book: &Book, i: usize, settings: &Settings) -> Result<String, String> {
    plan::winscp_args(book, i, None)?;
    let exe = settings.find_winscp().ok_or("WinSCP non trovato: installalo da winscp.net o indicalo dal menu Strumenti")?;
    if let Some(k) = plan::ssh_key(book, i) {
        check_key(&k)?;
    }
    let password = book.password(i).map_err(|e| e.to_string())?;
    if password.contains(['\r', '\n']) {
        return Err("La password contiene un a capo: WinSCP non può riceverla".into());
    }
    let pipe = if password.is_empty() { None } else { Some(win::SecretPipe::new().map_err(|e| format!("Pipe non creata: {e}"))?) };
    let args = plan::winscp_args(book, i, pipe.as_ref().map(|p| p.path.as_str()))?;
    let child = Command::new(&exe).args(args).spawn().map_err(|e| format!("WinSCP non parte: {e}"))?;
    if let Some(pipe) = pipe {
        let pid = child.id();
        std::thread::spawn(move || pipe.serve(&password, pid, Duration::from_secs(30)));
    }
    Ok(format!("{}: WinSCP avviato", book.get(i, "Name")))
}

pub struct Putty {
    pub child: Child,
    /// PuTTY si inserisce da solo nella finestra data; altrimenti va cercato e spostato.
    pub embeds: bool,
    pub note: &'static str,
}

pub fn putty(book: &Book, i: usize, settings: &Settings, parent: Option<isize>) -> Result<Putty, String> {
    let exe = settings
        .find_putty()
        .ok_or("PuTTY non trovato: indicalo dal menu Strumenti")?;
    let password = match book.get(i, "Protocol") {
        "SSH1" | "SSH2" => book.password(i).map_err(|e| e.to_string())?,
        _ => String::new(),
    };
    if let Some(k) = plan::ssh_key(book, i).filter(|_| plan::is_ssh(book, i)) {
        check_key(&k)?;
    }
    let caps = putty_caps(&exe).map_err(|e| format!("Non riesco a leggere PuTTY: {e}"))?;
    let mut note = "";
    let mut pipe = None;
    if password.contains(['\r', '\n']) {
        return Err("La password contiene un a capo: PuTTY non può riceverla".into());
    }
    if !password.is_empty() {
        if caps.pwfile {
            pipe = Some(win::SecretPipe::new().map_err(|e| format!("Pipe non creata: {e}"))?);
        } else {
            note = " - PuTTY è troppo vecchio per ricevere la password: aggiornalo alla 0.77 o successiva";
        }
    }
    let mut args = plan::putty_args(book, i, pipe.as_ref().map(|p| p.path.as_str()))?;
    let embeds = caps.embed && parent.is_some();
    if let Some(p) = parent.filter(|_| embeds) {
        args.extend(["-hwndparent".into(), p.to_string()]);
    }
    let child = Command::new(&exe).args(args).spawn().map_err(|e| format!("PuTTY non parte: {e}"))?;
    if let Some(pipe) = pipe {
        let pid = child.id();
        std::thread::spawn(move || pipe.serve(&password, pid, Duration::from_secs(30)));
    }
    Ok(Putty { child, embeds, note })
}

pub fn mstsc_path() -> PathBuf {
    system32("mstsc.exe")
}

fn mstsc() -> Command {
    Command::new(mstsc_path())
}

fn rdp_direct(book: &Book, i: usize, all_monitors: bool) -> Result<String, String> {
    let args = plan::mstsc_args(book, i, all_monitors)?;
    let target = format!("TERMSRV/{}", plan::host(book, i)?);
    let user = plan::full_user(book, i);
    let password = book.password(i).map_err(|e| e.to_string())?;
    let lease = if user.is_empty() || password.is_empty() {
        None
    } else {
        Some(Lease::take(target, &user, &password)?)
    };
    let mut child = mstsc().args(args).spawn().map_err(|e| format!("Desktop remoto non parte: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
        drop(lease);
    });
    Ok(format!("{}: Desktop remoto avviato", book.get(i, "Name")))
}

fn rdp_with_file(book: &Book, i: usize, all_monitors: bool) -> Result<String, String> {
    let password = book.password(i).map_err(|e| e.to_string())?;
    let secret = match password.as_str() {
        "" => None,
        p => Some(win::protect_for_rdp(p).map_err(|e| format!("DPAPI: {e}"))?),
    };
    let text = plan::rdp_file(book, i, secret.as_deref(), &win::local_drives(), all_monitors)?;
    let bytes: Vec<u8> = [0xFEFF].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    let path = TempFile(std::env::temp_dir().join(format!("imsRemoteBook-{}.rdp", win::random_name())));
    fs::File::create_new(&path.0)
        .and_then(|mut f| f.write_all(&bytes))
        .map_err(|e| format!("File .rdp non creato: {e}"))?;
    let mut child = mstsc().arg(&path.0).spawn().map_err(|e| format!("Desktop remoto non parte: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
        drop(path);
    });
    Ok(format!("{}: Desktop remoto avviato", book.get(i, "Name")))
}

struct TempFile(PathBuf);
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

// mstsc prende le credenziali da "TERMSRV/host". Le nostre restano solo finché serve; se
// l'utente ne aveva già salvate per lo stesso host, vengono rimesse a posto alla fine.

/// Tempo lasciato a mstsc per leggere le credenziali prima di sostituirle.
const SETTLE: Duration = Duration::from_secs(8);

struct Held {
    users: usize,
    current: win::SavedCredential,
    since: Instant,
    previous: Option<win::SavedCredential>,
}
static HELD: Mutex<Option<HashMap<String, Held>>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<HashMap<String, Held>>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

fn restore(target: &str, previous: &Option<win::SavedCredential>) {
    if previous.as_ref().is_none_or(|c| win::write_credential(target, c).is_err()) {
        win::delete_credential(target);
    }
}

struct Lease(String);

impl Lease {
    fn take(target: String, user: &str, password: &str) -> Result<Self, String> {
        let mut guard = held();
        let map = guard.get_or_insert_default();
        let new = win::session_credential(user, password);
        // Windows tiene una sola credenziale per host, qualunque sia la porta: due avvii
        // ravvicinati con utenti diversi se la scambierebbero.
        if map.get(&target).is_some_and(|h| h.current != new && h.since.elapsed() < SETTLE) {
            return Err("Stesso host appena aperto con un altro utente: riprova tra qualche secondo".into());
        }
        let previous = if map.contains_key(&target) { None } else { win::read_credential(&target) };
        win::write_credential(&target, &new).map_err(|e| format!("Credenziali di Windows: {e}"))?;
        let previous = map.remove(&target).map_or((0, previous), |h| (h.users, h.previous));
        let held = Held { users: previous.0 + 1, current: new, since: Instant::now(), previous: previous.1 };
        map.insert(target.clone(), held);
        Ok(Self(target))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut guard = held();
        let Some(map) = guard.as_mut() else { return };
        let Some(h) = map.get_mut(&self.0) else { return };
        h.users -= 1;
        if h.users == 0 {
            let h = map.remove(&self.0).unwrap();
            restore(&self.0, &h.previous);
        }
    }
}

/// Alla chiusura del programma: ripristina subito tutte le credenziali.
pub fn cleanup() {
    for (target, h) in held().take().into_iter().flatten() {
        restore(&target, &h.previous);
    }
}
