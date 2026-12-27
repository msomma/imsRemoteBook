//! Traduce una connessione in argomenti per PuTTY / mstsc. Codice puro, senza Windows.

use crate::confcons::Book;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Rdp,
    Putty(&'static str),
    Web(&'static str),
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
        _ => return None,
    })
}

/// Il nome host finisce su una riga di comando: niente che possa sembrare un'opzione.
pub fn host(book: &Book, i: usize) -> Result<String, String> {
    let h = book.get(i, "Hostname").trim();
    if h.is_empty() {
        return Err("La connessione non ha un nome host".into());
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
