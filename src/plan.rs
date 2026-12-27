//! Traduce una connessione in argomenti per PuTTY / mstsc. Codice puro, senza Windows.

use crate::confcons::Book;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Rdp,
    Putty(&'static str),
    Web(&'static str),
    Wsl,
    RustDesk,
}

/// Il protocollo da mostrare e usare. mRemoteNG non conosce RustDesk e trasformerebbe in RDP un
/// protocollo ignoto: nel file è quindi un'applicazione esterna (`IntApp`) di nome RustDesk.
pub fn protocol(book: &Book, i: usize) -> &str {
    let p = book.get(i, "Protocol");
    if p != "IntApp" {
        return p;
    }
    let mut owner = i;
    while book.inherits(owner, "Protocol") {
        owner = book.nodes[owner].parent.unwrap();
    }
    let app = [i, owner].map(|n| book.get(n, "ExtApp")).into_iter().find(|a| !a.is_empty());
    if app.is_some_and(|a| a.eq_ignore_ascii_case(RUSTDESK)) { RUSTDESK } else { p }
}

pub fn set_protocol(book: &mut Book, i: usize, protocol: &str) {
    if protocol == RUSTDESK {
        book.set(i, "ExtApp", RUSTDESK);
    }
    book.set(i, "Protocol", if protocol == RUSTDESK { "IntApp" } else { protocol });
}

pub const RUSTDESK: &str = "RustDesk";

pub fn kind_of(book: &Book, i: usize) -> Option<Kind> {
    kind(protocol(book, i))
}

pub fn kind(protocol: &str) -> Option<Kind> {
    Some(match protocol {
        "RDP" => Kind::Rdp,
        "SSH1" | "SSH2" => Kind::Putty("-ssh"),
        "Telnet" => Kind::Putty("-telnet"),
        "Rlogin" => Kind::Putty("-rlogin"),
        "RAW" => Kind::Putty("-raw"),
        "HTTP" => Kind::Web("http"),
        "HTTPS" => Kind::Web("https"),
        "WSL" => Kind::Wsl,
        RUSTDESK => Kind::RustDesk,
        _ => return None,
    })
}

/// Il nome host finisce su una riga di comando: niente che possa sembrare un'opzione.
pub fn host(book: &Book, i: usize) -> Result<String, String> {
    let h = book.get(i, "Hostname").trim();
    if h.is_empty() {
        return Err("La connessione non ha un nome host. Se è la WSL di questo computer, imposta il protocollo WSL".into());
    }
    let bad = |c: char| c.is_whitespace() || c.is_control() || "\"'<>|&;^%/\\".contains(c);
    if h.starts_with('-') || h.contains(bad) {
        return Err("Il nome host contiene caratteri non ammessi".into());
    }
    Ok(h.to_owned())
}

fn is_bare_ipv6(host: &str) -> bool {
    host.parse::<std::net::Ipv6Addr>().is_ok()
}

pub fn host_port(host: &str, port: Option<u16>) -> String {
    let h = if is_bare_ipv6(host) { format!("[{host}]") } else { host.to_owned() };
    port.map_or(h.clone(), |p| format!("{h}:{p}"))
}

/// `DOMINIO\utente`, se il dominio è indicato e non è già dentro il nome utente.
pub fn full_user(book: &Book, i: usize) -> String {
    let (user, domain) = (book.get(i, "Username").trim(), book.get(i, "Domain").trim());
    if user.is_empty() || domain.is_empty() || user.contains(['\\', '@']) {
        user.to_owned()
    } else {
        format!("{domain}\\{user}")
    }
}

pub fn putty_args(book: &Book, i: usize, pwfile: Option<&str>) -> Result<Vec<String>, String> {
    let protocol = book.get(i, "Protocol");
    let Some(Kind::Putty(flag)) = kind(protocol) else {
        return Err(format!("{protocol} non si apre con PuTTY"));
    };
    let host = host(book, i)?;
    let mut a: Vec<String> = Vec::new();
    let session = book.get(i, "PuttySession");
    if !session.is_empty() {
        a.extend(["-load".into(), session.into()]);
    }
    a.push(flag.into());
    if flag == "-ssh" {
        a.push(if protocol == "SSH1" { "-1" } else { "-2" }.into());
        let user = book.get(i, "Username").trim();
        if !user.is_empty() {
            a.extend(["-l".into(), user.into()]);
        }
        if let Some(p) = pwfile {
            a.extend(["-pwfile".into(), p.into()]);
        }
        a.extend(split_args(book.get(i, "SSHOptions")));
    }
    if let Some(p) = book.port(i) {
        a.extend(["-P".into(), p.to_string()]);
    }
    a.push(host);
    Ok(a)
}

/// Argomenti di wsl.exe. L'host è il nome della distribuzione; vuoto indica quella predefinita.
pub fn wsl_args(book: &Book, i: usize) -> Result<Vec<String>, String> {
    let mut a: Vec<String> = Vec::new();
    for (option, key) in [("-d", "Hostname"), ("-u", "Username")] {
        let v = book.get(i, key).trim();
        if v.is_empty() || (key == "Hostname" && v.eq_ignore_ascii_case("localhost")) {
            continue;
        }
        if v.starts_with('-') || v.contains(|c: char| c.is_control() || "\"'<>|&;^%/\\".contains(c)) {
            return Err("Distribuzione o utente WSL non validi".into());
        }
        a.extend([option.into(), v.into()]);
    }
    a.extend(["--cd".into(), "~".into()]);
    Ok(a)
}

pub fn is_ssh(book: &Book, i: usize) -> bool {
    kind_of(book, i) == Some(Kind::Putty("-ssh"))
}

/// La chiave privata SSH: l'opzione `-i` dentro "Opzioni SSH", che anche mRemoteNG passa a PuTTY.
pub fn ssh_key(book: &Book, i: usize) -> Option<String> {
    let a = split_args(book.get(i, "SSHOptions"));
    let n = a.iter().position(|x| x == "-i")?;
    a.get(n + 1).cloned()
}

/// Le stesse opzioni SSH con un'altra chiave; vuota la toglie.
pub fn with_ssh_key(options: &str, key: &str) -> String {
    let mut a = split_args(options);
    while let Some(n) = a.iter().position(|x| x == "-i") {
        a.drain(n..(n + 2).min(a.len()));
    }
    if !key.is_empty() {
        a.splice(0..0, ["-i".to_owned(), key.to_owned()]);
    }
    let quote = |s: String| if s.is_empty() || s.contains(char::is_whitespace) { format!("\"{s}\"") } else { s };
    a.into_iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// Comando da incollare nel server per accettare la chiave: aggiunge la parte pubblica del file
/// .ppk ad `authorized_keys`, se non c'è già.
pub fn authorize_command(ppk: &str) -> Result<String, String> {
    let bad = || "Il file della chiave non è un .ppk valido".to_owned();
    let mut lines = ppk.lines();
    let kind = lines.next().and_then(|l| l.strip_prefix("PuTTY-User-Key-File-")).and_then(|l| l.split_once(": ")).ok_or_else(bad)?.1.trim();
    let count: usize = lines.find_map(|l| l.strip_prefix("Public-Lines: ")).and_then(|n| n.trim().parse().ok()).ok_or_else(bad)?;
    let public: String = lines.take(count).map(str::trim).collect();
    let safe = |s: &str, extra: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c));
    if !safe(kind, "-@.") || !safe(&public, "+/=") {
        return Err(bad());
    }
    Ok(format!(
        "umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && {{ grep -qF '{public}' ~/.ssh/authorized_keys || \
         printf '\\n%s\\n' '{kind} {public} imsRemoteBook' >> ~/.ssh/authorized_keys; }} && echo Chiave autorizzata"
    ))
}

/// Server RustDesk proprio e la sua chiave pubblica. Stanno in `UserField`, il campo libero di
/// mRemoteNG, come `server?key=chiave`.
pub fn rustdesk_server(book: &Book, i: usize) -> (&str, &str) {
    let v = book.get(i, "UserField").trim();
    v.split_once("?key=").unwrap_or((v, ""))
}

pub fn set_rustdesk_server(book: &mut Book, i: usize, server: &str, key: &str) -> Result<(), String> {
    let server = server.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
    let key = key.trim();
    let only = |s: &str, extra: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c));
    if server.starts_with('-') || !only(server, ".-_:") {
        return Err("Il server RustDesk è un nome o un IP, per esempio rustdesk.esempio.it".into());
    }
    if !only(key, "+/=") {
        return Err("La chiave del server RustDesk contiene caratteri non ammessi".into());
    }
    let value = if key.is_empty() { server.to_owned() } else { format!("{server}?key={key}") };
    book.set(i, "UserField", &value);
    Ok(())
}

/// La chiave già nota per un server, da qualunque connessione o cartella del file.
fn known_key(book: &Book, server: &str) -> String {
    let same = |n: &usize| rustdesk_server(book, *n).0.eq_ignore_ascii_case(server) && !rustdesk_server(book, *n).1.is_empty();
    book.order().into_iter().find(same).map_or(String::new(), |n| rustdesk_server(book, n).1.to_owned())
}

/// Cambia il server: la sua chiave, se già nota, arriva da sola. Vuoto è il server pubblico.
pub fn choose_rustdesk_server(book: &mut Book, i: usize, server: &str) -> Result<(), String> {
    let server = server.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
    if ["", "public", "pubblico"].iter().any(|p| server.eq_ignore_ascii_case(p)) {
        return set_rustdesk_server(book, i, "", "");
    }
    let mut key = known_key(book, server);
    let (old, typed) = rustdesk_server(book, i);
    if key.is_empty() && old.is_empty() {
        // Chiave scritta prima del server.
        key = typed.to_owned();
    }
    set_rustdesk_server(book, i, server, &key)
}

/// La chiave è del server, non della connessione: vale ovunque il file usi quel server.
pub fn choose_rustdesk_key(book: &mut Book, i: usize, key: &str) -> Result<(), String> {
    let server = rustdesk_server(book, i).0.to_owned();
    if server.is_empty() {
        return set_rustdesk_server(book, i, "", key);
    }
    for n in book.order() {
        if !book.inherits(n, "UserField") && rustdesk_server(book, n).0.eq_ignore_ascii_case(&server) {
            set_rustdesk_server(book, n, &server, key)?;
        }
    }
    Ok(())
}

/// Una connessione appena passata a RustDesk prende il server della cartella, se c'è.
pub fn inherit_rustdesk_server(book: &mut Book, i: usize) {
    let from_folder = book.nodes[i].parent.is_some_and(|p| !rustdesk_server(book, p).0.is_empty());
    if from_folder && book.get(i, "UserField").is_empty() {
        book.set_inherit(i, "UserField", true);
    }
}

/// Argomenti di RustDesk. L'ID sta nel nome host; va bene anche un IP o `id@server?key=...`.
/// Senza server si chiede quello pubblico (`@public`), qualunque sia quello impostato in RustDesk.
fn rustdesk_target(book: &Book, i: usize) -> Result<String, String> {
    // RustDesk mostra gli ID a gruppi: "123 456 789".
    let id: String = book.get(i, "Hostname").split_whitespace().collect();
    if id.is_empty() {
        return Err("Scrivi l'ID di RustDesk nella configurazione".into());
    }
    if id.starts_with('-') || !id.chars().all(|c| c.is_ascii_alphanumeric() || "@.:-_/?=+".contains(c)) {
        return Err("L'ID di RustDesk contiene caratteri non ammessi".into());
    }
    let (server, key) = rustdesk_server(book, i);
    // Un IP o un nome con la porta è una connessione diretta: non passa da nessun server.
    let direct = id.contains(['@', '.', ':']);
    Ok(match (server.is_empty(), key.is_empty()) {
        _ if direct => id,
        (true, _) => format!("{id}@public"),
        (_, true) => format!("{id}@{server}"),
        _ => format!("{id}@{server}?key={key}"),
    })
}

/// Il link con cui comandare RustDesk, e `ID@server` da riconoscere nel titolo della finestra.
/// La password vi sta in chiaro: va mandato con un messaggio, mai sulla riga di comando.
pub fn rustdesk_uri(book: &Book, i: usize, files: bool, password: &str) -> Result<(String, String), String> {
    let full = rustdesk_target(book, i)?;
    let (target, key) = full.split_once("?key=").unwrap_or((&full, ""));
    if target.contains('?') {
        return Err("L'ID di RustDesk contiene caratteri non ammessi".into());
    }
    let mut uri = format!("rustdesk://{}/{target}", if files { "file-transfer" } else { "connect" });
    let params = [("key", key), ("password", password)].into_iter().filter(|(_, v)| !v.is_empty());
    for (n, (name, value)) in params.enumerate() {
        uri += &format!("{}{name}=", if n == 0 { '?' } else { '&' });
        for b in value.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { uri.push(b as char) } else { uri += &format!("%{b:02X}") }
        }
    }
    Ok((uri, target.to_owned()))
}

/// Controlla l'indirizzo, prima di aprire una scheda vuota.
pub fn check_address(book: &Book, i: usize) -> Result<(), String> {
    match kind_of(book, i) {
        Some(Kind::Wsl) => wsl_args(book, i).map(|_| ()),
        Some(Kind::RustDesk) => rustdesk_uri(book, i, false, "").map(|_| ()),
        _ => host(book, i).map(|_| ()),
    }
}

/// Argomenti di WinSCP. `password` è il percorso da cui leggerla.
pub fn winscp_args(book: &Book, i: usize, password: Option<&str>) -> Result<Vec<String>, String> {
    if !is_ssh(book, i) {
        return Err("Il trasferimento file funziona solo con le connessioni SSH e RustDesk".into());
    }
    let mut a = vec![format!("sftp://{}/", host_port(&host(book, i)?, book.port(i))), "/newinstance".into()];
    let user = book.get(i, "Username").trim();
    if !user.is_empty() {
        a.push(format!("/username={user}"));
    }
    if let Some(k) = ssh_key(book, i) {
        a.push(format!("/privatekey={k}"));
    }
    if let Some(p) = password {
        a.extend([format!("/password={p}"), "/passwordsfromfiles".into()]);
    }
    Ok(a)
}

/// Attributo nostro, che mRemoteNG ignora (il nome è quello che aveva il programma): come controllare se il server risponde.
pub const CHECK: &str = "RubricaControllo";

/// Controllo di raggiungibilità: da solo, solo a richiesta, o mai.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CheckMode {
    Auto,
    Manual,
    Off,
}

impl CheckMode {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => Self::Auto,
            "manuale" => Self::Manual,
            "off" => Self::Off,
            _ => return None,
        })
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manuale",
            Self::Off => "off",
        }
    }
}

/// La modalità scelta per la connessione o, risalendo, per la cartella più vicina; `None` se vale
/// quella generale. Il secondo valore dice se viene da una cartella.
pub fn check_choice(book: &Book, i: usize) -> (Option<CheckMode>, bool) {
    let mut at = Some(i);
    while let Some(n) = at {
        let mode = CheckMode::parse(book.get(n, CHECK));
        if mode.is_some() {
            return (mode, n != i);
        }
        at = book.nodes[n].parent;
    }
    (None, false)
}

/// La modalità effettiva. Se il controllo generale è disattivato, lo è ovunque.
pub fn check_mode(book: &Book, i: usize, general: CheckMode) -> CheckMode {
    if general == CheckMode::Off { general } else { check_choice(book, i).0.unwrap_or(general) }
}

/// Dove provare a collegarsi per sapere se il server risponde. `None` se non ha senso: WSL,
/// host mancante, o server raggiungibile solo attraverso un gateway.
pub fn probe_target(book: &Book, i: usize) -> Option<(String, u16)> {
    let default = match book.get(i, "Protocol") {
        "RDP" if uses_gateway(book, i) => return None,
        "RDP" => 3389,
        "SSH1" | "SSH2" => 22,
        "Telnet" => 23,
        "Rlogin" => 513,
        "HTTP" => 80,
        "HTTPS" => 443,
        _ => return None,
    };
    if book.nodes[i].is_folder {
        return None;
    }
    Some((host(book, i).ok()?, book.port(i).unwrap_or(default)))
}

/// Divide sugli spazi rispettando le virgolette.
fn split_args(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quote, mut open) = (Vec::new(), String::new(), None, false);
    for c in s.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => (quote, open) = (Some(c), true),
            None if c.is_whitespace() => {
                if open || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                open = false;
            }
            None => cur.push(c),
        }
    }
    if open || !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn uses_gateway(book: &Book, i: usize) -> bool {
    !matches!(book.get(i, "RDGatewayUsageMethod"), "" | "Never")
        && !book.get(i, "RDGatewayHostname").trim().is_empty()
}

/// `all_monitors`: a schermo intero, e il server vede tanti schermi quanti ne ha questo PC.
pub fn mstsc_args(book: &Book, i: usize, all_monitors: bool) -> Result<Vec<String>, String> {
    let mut a = vec![format!("/v:{}", host_port(&host(book, i)?, book.port(i)))];
    if book.flag(i, "ConnectToConsole") {
        a.push("/admin".into());
    }
    if uses_gateway(book, i) {
        a.push(format!("/g:{}", book.get(i, "RDGatewayHostname").trim()));
    }
    if all_monitors {
        a.push("/multimon".into());
    }
    Ok(a)
}

/// Contenuto di un file .rdp con le opzioni della connessione.
/// `password_hex` è la password già protetta con DPAPI, `local_drives` es. `C:\;D:\;`.
pub fn rdp_file(book: &Book, i: usize, password_hex: Option<&str>, local_drives: &str, all_monitors: bool) -> Result<String, String> {
    let get = |k| book.get(i, k);
    let on = |k| book.flag(i, k) as u8;
    let off = |k| !book.flag(i, k) as u8;
    let mut l: Vec<String> = vec![
        format!("full address:s:{}", host_port(&host(book, i)?, book.port(i))),
        format!("username:s:{}", full_user(book, i)),
        "prompt for credentials:i:0".into(),
        format!("administrative session:i:{}", on("ConnectToConsole")),
        format!("enablecredsspsupport:i:{}", on("UseCredSsp")),
        format!("authentication level:i:{}", match get("RDPAuthenticationLevel") {
            "NoAuth" => 0,
            "AuthRequired" => 1,
            _ => 2,
        }),
        format!("session bpp:i:{}", match get("Colors") {
            "Colors256" => 8,
            "Colors15Bit" => 15,
            "Colors16Bit" => 16,
            "Colors24Bit" => 24,
            _ => 32,
        }),
        format!("disable wallpaper:i:{}", off("DisplayWallpaper")),
        format!("disable themes:i:{}", off("DisplayThemes")),
        format!("allow font smoothing:i:{}", on("EnableFontSmoothing")),
        format!("allow desktop composition:i:{}", on("EnableDesktopComposition")),
        format!("disable full window drag:i:{}", on("DisableFullWindowDrag")),
        format!("disable menu anims:i:{}", on("DisableMenuAnimations")),
        format!("bitmapcachepersistenable:i:{}", on("CacheBitmaps")),
        format!("redirectclipboard:i:{}", on("RedirectClipboard")),
        format!("redirectprinters:i:{}", on("RedirectPrinters")),
        format!("redirectcomports:i:{}", on("RedirectPorts")),
        format!("redirectsmartcards:i:{}", on("RedirectSmartCards")),
        format!("audiocapturemode:i:{}", on("RedirectAudioCapture")),
        format!("keyboardhook:i:{}", if book.flag(i, "RedirectKeys") { 1 } else { 0 }),
        format!("audiomode:i:{}", match get("RedirectSound") {
            "BringToThisComputer" => 0,
            "LeaveAtRemoteComputer" => 1,
            _ => 2,
        }),
        format!("drivestoredirect:s:{}", match get("RedirectDiskDrives") {
            "All" => "*",
            "Local" => local_drives,
            "Custom" => get("RedirectDiskDrivesCustom"),
            _ => "",
        }),
    ];
    let resolution = get("Resolution");
    let size = resolution.strip_prefix("Res").and_then(|r| r.split_once('x'));
    if all_monitors {
        l.push("screen mode id:i:2".into());
        l.push("use multimon:i:1".into());
    } else if let Some((w, h)) = size {
        l.push("screen mode id:i:1".into());
        l.push(format!("desktopwidth:i:{w}"));
        l.push(format!("desktopheight:i:{h}"));
    } else if resolution == "Fullscreen" {
        l.push("screen mode id:i:2".into());
    } else {
        l.push("screen mode id:i:1".into());
        l.push("dynamic resolution:i:1".into());
    }
    if uses_gateway(book, i) {
        l.push(format!("gatewayhostname:s:{}", get("RDGatewayHostname").trim()));
        l.push(format!("gatewayusagemethod:i:{}", if get("RDGatewayUsageMethod") == "Always" { 1 } else { 2 }));
        l.push("gatewayprofileusagemethod:i:1".into());
    }
    if !get("LoadBalanceInfo").is_empty() {
        l.push(format!("loadbalanceinfo:s:{}", get("LoadBalanceInfo")));
    }
    if !get("StartProgram").is_empty() {
        l.push(format!("alternate shell:s:{}", get("StartProgram")));
        l.push(format!("shell working directory:s:{}", get("StartProgramWorkDir")));
    }
    if let Some(p) = password_hex {
        l.push(format!("password 51:b:{p}"));
    }
    // Un a capo dentro un valore aggiungerebbe righe di configurazione.
    if l.iter().any(|x| x.contains(['\r', '\n'])) {
        return Err("Un campo della connessione contiene un a capo".into());
    }
    Ok(l.join("\r\n") + "\r\n")
}
