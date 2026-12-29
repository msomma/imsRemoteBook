//! Le proprietà mostrate nel pannello Configurazione.

use crate::{
    confcons::Book,
    plan::{check_choice, choose_rustdesk_key, choose_rustdesk_server, inherit_rustdesk_server, kind_of, protocol, rustdesk_server, set_protocol, ssh_key, with_ssh_key, Kind, CHECK, RUSTDESK},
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
    RustDesk,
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
    ("RAW", "RAW"), ("HTTP", "HTTP"), ("HTTPS", "HTTPS"), ("WSL", "WSL (questo computer)"), (RUSTDESK, "RustDesk"),
];
pub const CHECKS: &[(&str, &str)] = &[("", "Predefinito"), ("auto", "Automatico"), ("manuale", "Manuale"), ("off", "Disattivato")];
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

/// Non è un attributo del file: è l'opzione `-i` dentro `SSHOptions`.
pub const SSH_KEY: &str = "SSHKey";

/// Le due parti di `UserField` nelle connessioni RustDesk.
const RD_SERVER: &str = "RustDeskServer";
const RD_KEY: &str = "RustDeskKey";

pub static PROPS: &[Prop] = &[
    p("Schermo", "Name", "Nome", Text, All, "Il nome mostrato nell'albero delle connessioni."),
    p("Schermo", "Descr", "Descrizione", Text, All, "Una nota libera. Si può cercare."),
    p("Connessione", "Protocol", "Tipo Protocollo", Choice(PROTOCOLS), All, "RDP apre Desktop remoto; SSH, Telnet, Rlogin e RAW aprono PuTTY; HTTP e HTTPS il browser; RustDesk il programma installato."),
    p("Connessione", "Hostname", "Nome host / IP", Text, All, "L'indirizzo a cui connettersi. Per la WSL è il nome della distribuzione, o vuoto per quella predefinita; per RustDesk è l'ID."),
    p("Connessione", "Port", "Porta", Port, All, "La porta del servizio."),
    p("Connessione", "Username", "Nome utente", Text, All, "L'utente con cui accedere."),
    p("Connessione", "Password", "Password", Password, All, "Salvata cifrata, nel file o sul server condiviso."),
    p("Connessione", CHECK, "Raggiungibilità", Choice(CHECKS), All, "Quando controllare se il server risponde: da solo, solo a richiesta o mai. Su una cartella vale per tutto il contenuto."),
    p("Connessione", "Domain", "Dominio", Text, Rdp, "Il dominio Windows dell'utente."),
    p("Protocollo", "ConnectToConsole", "Sessione console", Bool, Rdp, "Si collega alla sessione amministrativa del server (come mstsc /admin)."),
    p("Protocollo", "UseCredSsp", "Usa CredSSP", Bool, Rdp, "Autenticazione a livello di rete (NLA). Di solito va lasciata attiva."),
    p("Protocollo", "RDPAuthenticationLevel", "Verifica del server", Choice(AUTH), Rdp, "Cosa fare se il certificato del server non è verificabile."),
    p("Protocollo", "PuttySession", "Sessione PuTTY", Text, Putty, "La sessione salvata in PuTTY da cui prendere caratteri, colori e chiavi."),
    p("Protocollo", SSH_KEY, "Chiave SSH", Text, Putty, "File .ppk usato al posto della password. Clic per sceglierlo; impostato su una cartella può valere per tutto il contenuto (tasto destro)."),
    p("Protocollo", "SSHOptions", "Opzioni SSH", Text, Putty, "Argomenti aggiuntivi per PuTTY, per esempio -L 8080:localhost:80."),
    p("Protocollo", RD_SERVER, "Server RustDesk", Text, RustDesk, "Il tuo server (self hosted), nome o IP: la chiave, se già nota, arriva da sola. Vuoto: server pubblico."),
    p("Protocollo", RD_KEY, "Chiave del server", Text, RustDesk, "La Key del server RustDesk. Si scrive una volta: vale per tutte le connessioni con lo stesso server."),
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
    /// L'attributo del file che contiene questa proprietà.
    pub fn attr(&self) -> &'static str {
        match self.key {
            SSH_KEY => "SSHOptions",
            RD_SERVER | RD_KEY => "UserField",
            k => k,
        }
    }

    /// Il nome di ciò che si eredita: alcune proprietà condividono lo stesso attributo.
    pub fn inherited_label(&self) -> &'static str {
        match self.key {
            SSH_KEY | "SSHOptions" => "Chiave SSH e Opzioni SSH",
            RD_SERVER | RD_KEY => "Server RustDesk e Chiave del server",
            _ => self.label,
        }
    }

    /// Il valore da modificare (non per le password).
    pub fn value(&self, book: &Book, i: usize) -> String {
        match self.key {
            SSH_KEY => ssh_key(book, i).unwrap_or_default(),
            RD_SERVER => rustdesk_server(book, i).0.to_owned(),
            RD_KEY => rustdesk_server(book, i).1.to_owned(),
            CHECK => check_choice(book, i).0.map_or("", |m| m.key()).to_owned(),
            "Protocol" => protocol(book, i).to_owned(),
            k => book.get(i, k).to_owned(),
        }
    }

    /// Il valore mostrato viene da una cartella.
    pub fn from_folder(&self, book: &Book, i: usize) -> bool {
        if self.key == CHECK { check_choice(book, i).1 } else { book.inherits(i, self.attr()) }
    }

    /// L'etichetta: il nome host cambia significato con il protocollo.
    pub fn label(&self, book: &Book, i: usize) -> &'static str {
        match (self.key, kind_of(book, i)) {
            ("Hostname", Some(Kind::RustDesk)) => "ID RustDesk",
            ("Hostname", Some(Kind::Wsl)) => "Distribuzione",
            _ => self.label,
        }
    }

    pub fn applies(&self, book: &Book, i: usize) -> bool {
        if book.nodes[i].is_folder {
            return true;
        }
        // RustDesk e la WSL non hanno porta né nulla da controllare; l'utente serve solo alla WSL.
        match (kind_of(book, i), self.key) {
            (Some(Kind::RustDesk), "Port" | "Username" | CHECK) | (Some(Kind::Wsl), "Port" | "Password" | CHECK) => return false,
            _ => {}
        }
        match self.only {
            All => true,
            Rdp => kind_of(book, i) == Some(Kind::Rdp),
            Putty => matches!(kind_of(book, i), Some(Kind::Putty(_))),
            RustDesk => kind_of(book, i) == Some(Kind::RustDesk),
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
        let v = self.value(book, i);
        match self.edit {
            _ if self.key == RD_SERVER && v.is_empty() && !book.nodes[i].is_folder => "Pubblico".into(),
            Password if !v.is_empty() => "••••••••".into(),
            _ => self.choices().iter().find(|(k, _)| k.eq_ignore_ascii_case(&v)).map_or(v.clone(), |(_, l)| l.to_string()),
        }
    }
}

/// Fa ereditare la proprietà a tutto il contenuto della cartella. I valori propri restano nel file
/// e tornano attivi togliendo l'eredità.
pub fn inherit_all(book: &mut Book, folder: usize, prop: &Prop) -> usize {
    let inside: Vec<usize> = book.order().into_iter().filter(|i| *i != folder && book.is_inside(*i, folder)).collect();
    let mut count = 0;
    for i in inside {
        if !prop.applies(book, i) || book.inherits(i, prop.attr()) {
            continue;
        }
        book.set_inherit(i, prop.attr(), true);
        count += !book.nodes[i].is_folder as usize;
    }
    count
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
    if prop.value(book, i) == value {
        return Ok(false);
    }
    if prop.key == SSH_KEY {
        if value.contains(['"', '\'']) {
            return Err("Il percorso della chiave non può contenere virgolette".into());
        }
        let options = with_ssh_key(book.get(i, "SSHOptions"), value);
        book.set(i, "SSHOptions", &options);
        return Ok(true);
    }
    match prop.key {
        RD_SERVER | RD_KEY => {
            let choose = if prop.key == RD_SERVER { choose_rustdesk_server } else { choose_rustdesk_key };
            return choose(book, i, value).map(|_| true);
        }
        "Name" if value.is_empty() => return Err("Il nome non può essere vuoto".into()),
        "Port" if value.parse::<u16>().map_or(true, |p| p == 0) => return Err("La porta va da 1 a 65535".into()),
        "Protocol" => {
            // La porta segue il protocollo solo se era quella predefinita.
            if let (true, Some(new)) = (default_port(book.get(i, "Protocol")) == Some(book.get(i, "Port")), default_port(value)) {
                book.set(i, "Port", new);
            }
            set_protocol(book, i, value);
            if value == RUSTDESK {
                inherit_rustdesk_server(book, i);
            }
            return Ok(true);
        }
        _ => {}
    }
    book.set(i, prop.key, value);
    Ok(true)
}
