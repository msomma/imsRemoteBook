//! Le proprietà mostrate nel pannello Configurazione.

use crate::{
    confcons::Book,
    plan::{kind, Kind},
};

pub enum Edit {
    Text,
    Password,
    Port,
    Bool,
    Choice(&'static [(&'static str, &'static str)]),
}

#[derive(PartialEq)]
pub enum For {
    All,
    Rdp,
    Putty,
}

pub struct Prop {
    pub category: &'static str,
    pub key: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub edit: Edit,
    pub only: For,
}

const fn p(category: &'static str, key: &'static str, label: &'static str, edit: Edit, only: For, help: &'static str) -> Prop {
    Prop { category, key, label, help, edit, only }
}

use Edit::*;
use For::*;

const PROTOCOLS: &[(&str, &str)] = &[
    ("RDP", "RDP"), ("SSH2", "SSH"), ("SSH1", "SSH versione 1"), ("Telnet", "Telnet"), ("Rlogin", "Rlogin"),
    ("RAW", "RAW"), ("HTTP", "HTTP"), ("HTTPS", "HTTPS"),
];
const RESOLUTIONS: &[(&str, &str)] = &[
    ("FitToWindow", "Adatta alla scheda"), ("SmartSize", "Ridimensiona l'immagine"), ("Fullscreen", "Schermo intero"),
    ("Res1024x768", "1024x768"), ("Res1280x800", "1280x800"), ("Res1280x1024", "1280x1024"), ("Res1366x768", "1366x768"),
    ("Res1440x900", "1440x900"), ("Res1600x900", "1600x900"), ("Res1680x1050", "1680x1050"), ("Res1920x1080", "1920x1080"),
];
const COLORS: &[(&str, &str)] = &[
    ("Colors15Bit", "15 bit"), ("Colors16Bit", "16 bit"), ("Colors24Bit", "24 bit"), ("Colors32Bit", "32 bit"),
];
const AUTH: &[(&str, &str)] = &[
    ("NoAuth", "Connetti sempre"), ("AuthRequired", "Rifiuta se non verificato"), ("WarnOnFailedAuth", "Avvisa se non verificato"),
];
const DISKS: &[(&str, &str)] = &[("None", "Nessuno"), ("Local", "Dischi locali"), ("All", "Tutti")];
const SOUND: &[(&str, &str)] = &[
    ("BringToThisComputer", "Su questo computer"), ("LeaveAtRemoteComputer", "Sul computer remoto"), ("DoNotPlay", "Non riprodurre"),
];
const GATEWAY: &[(&str, &str)] = &[("Never", "Mai"), ("Always", "Sempre"), ("Detect", "Rileva")];

pub static PROPS: &[Prop] = &[
    p("Schermo", "Name", "Nome", Text, All, "Il nome mostrato nell'albero delle connessioni."),
    p("Schermo", "Descr", "Descrizione", Text, All, "Una nota libera. Si può cercare."),
    p("Connessione", "Hostname", "Nome host / IP", Text, All, "L'indirizzo a cui connettersi."),
    p("Connessione", "Port", "Porta", Port, All, "La porta del servizio."),
    p("Connessione", "Username", "Nome utente", Text, All, "L'utente con cui accedere."),
    p("Connessione", "Password", "Password", Password, All, "Salvata cifrata nel file di connessioni."),
    p("Connessione", "Domain", "Dominio", Text, Rdp, "Il dominio Windows dell'utente."),
    p("Protocollo", "Protocol", "Protocollo", Choice(PROTOCOLS), All, "RDP apre Desktop remoto; SSH, Telnet, Rlogin e RAW aprono PuTTY; HTTP e HTTPS il browser."),
    p("Protocollo", "ConnectToConsole", "Sessione console", Bool, Rdp, "Si collega alla sessione amministrativa del server (come mstsc /admin)."),
    p("Protocollo", "UseCredSsp", "Usa CredSSP", Bool, Rdp, "Autenticazione a livello di rete (NLA). Di solito va lasciata attiva."),
    p("Protocollo", "RDPAuthenticationLevel", "Verifica del server", Choice(AUTH), Rdp, "Cosa fare se il certificato del server non è verificabile."),
    p("Protocollo", "PuttySession", "Sessione PuTTY", Text, Putty, "La sessione salvata in PuTTY da cui prendere caratteri, colori e chiavi."),
    p("Protocollo", "SSHOptions", "Opzioni SSH", Text, Putty, "Argomenti aggiuntivi per PuTTY, per esempio -L 8080:localhost:80."),
    p("Gateway", "RDGatewayUsageMethod", "Usa gateway", Choice(GATEWAY), Rdp, "Quando passare da un Gateway Desktop remoto."),
    p("Gateway", "RDGatewayHostname", "Host del gateway", Text, Rdp, "L'indirizzo del Gateway Desktop remoto."),
    p("Aspetto", "Resolution", "Risoluzione", Choice(RESOLUTIONS), Rdp, "Le dimensioni del desktop remoto."),
    p("Aspetto", "Colors", "Colori", Choice(COLORS), Rdp, "La profondità di colore."),
    p("Aspetto", "DisplayWallpaper", "Sfondo", Bool, Rdp, "Mostra lo sfondo del desktop remoto."),
    p("Aspetto", "DisplayThemes", "Temi", Bool, Rdp, "Mostra i temi del desktop remoto."),
    p("Aspetto", "EnableFontSmoothing", "Caratteri smussati", Bool, Rdp, "Attiva ClearType nella sessione remota."),
    p("Aspetto", "CacheBitmaps", "Cache immagini", Bool, Rdp, "Conserva le immagini su disco per velocizzare le sessioni."),
    p("Risorse locali", "RedirectClipboard", "Appunti", Bool, Rdp, "Copia e incolla fra questo computer e la sessione."),
    p("Risorse locali", "RedirectDiskDrives", "Dischi", Choice(DISKS), Rdp, "I dischi di questo computer visibili nella sessione."),
    p("Risorse locali", "RedirectPrinters", "Stampanti", Bool, Rdp, "Rende disponibili le stampanti di questo computer."),
    p("Risorse locali", "RedirectSmartCards", "Smart card", Bool, Rdp, "Rende disponibili le smart card di questo computer."),
    p("Risorse locali", "RedirectSound", "Audio", Choice(SOUND), Rdp, "Dove riprodurre l'audio della sessione."),
    p("Risorse locali", "RedirectKeys", "Tasti di Windows", Bool, Rdp, "Invia alla sessione le combinazioni come Alt+Tab."),
];

pub const YES_NO: &[(&str, &str)] = &[("true", "Sì"), ("false", "No")];

impl Prop {
    pub fn applies(&self, book: &Book, i: usize) -> bool {
        match self.only {
            All => true,
            _ if book.nodes[i].is_folder => true,
            Rdp => kind(book.get(i, "Protocol")) == Some(Kind::Rdp),
            Putty => matches!(kind(book.get(i, "Protocol")), Some(Kind::Putty(_))),
        }
    }

    pub fn choices(&self) -> &'static [(&'static str, &'static str)] {
        match self.edit {
            Bool => YES_NO,
            Choice(c) => c,
            _ => &[],
        }
    }

    pub fn display(&self, book: &Book, i: usize) -> String {
        let v = book.get(i, self.key);
        match self.edit {
            Password if !v.is_empty() => "••••••••".into(),
            _ => self.choices().iter().find(|(k, _)| k.eq_ignore_ascii_case(v)).map_or(v, |(_, l)| l).to_owned(),
        }
    }
}

fn default_port(protocol: &str) -> Option<&'static str> {
    Some(match protocol {
        "RDP" => "3389",
        "SSH1" | "SSH2" => "22",
        "Telnet" => "23",
        "Rlogin" => "513",
        "HTTP" => "80",
        "HTTPS" => "443",
        _ => return None,
    })
}

/// Applica una modifica fatta dall'utente. `Ok(false)` se il valore era già quello.
pub fn apply(book: &mut Book, i: usize, prop: &Prop, value: &str) -> Result<bool, String> {
    let value = if matches!(prop.edit, Password) { value } else { value.trim() };
    if matches!(prop.edit, Password) {
        if book.password(i).is_ok_and(|p| p == value) {
            return Ok(false);
        }
        book.set_password(i, value);
        return Ok(true);
    }
    if book.get(i, prop.key) == value {
        return Ok(false);
    }
    match prop.key {
        "Name" if value.is_empty() => return Err("Il nome non può essere vuoto".into()),
        "Port" if value.parse::<u16>().map_or(true, |p| p == 0) => return Err("La porta va da 1 a 65535".into()),
        "Protocol" => {
            // La porta segue il protocollo solo se era quella predefinita.
            if let (true, Some(new)) = (default_port(book.get(i, "Protocol")) == Some(book.get(i, "Port")), default_port(value)) {
                book.set(i, "Port", new);
            }
        }
        _ => {}
    }
    book.set(i, prop.key, value);
    Ok(true)
}
