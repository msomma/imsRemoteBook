//! Lettura e scrittura dei file `confCons.xml` di mRemoteNG, formato 2.6 - 2.9.

use std::collections::HashMap;

use aes_gcm::{
    aead::{consts::U16, Aead, KeyInit, Payload},
    aes::Aes256,
    AesGcm, Nonce,
};
use base64::Engine;

/// Chiave usata da mRemoteNG quando il file non ha una password propria. È pubblica.
pub const DEFAULT_PASSWORD: &str = "mR3m";
const SALT: usize = 16;
const NONCE: usize = 16;
/// Limite di sicurezza: un file malformato non deve bloccare il programma per ore.
const MAX_ITERATIONS: u32 = 10_000_000;

#[derive(Debug, PartialEq)]
pub enum Error {
    /// Il file è protetto da una password diversa da quella fornita.
    WrongPassword,
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::WrongPassword => write!(f, "Password del file errata o mancante"),
            Error::Other(s) => write!(f, "{s}"),
        }
    }
}

fn other<T>(s: impl Into<String>) -> Result<T, Error> {
    Err(Error::Other(s.into()))
}

#[derive(Clone)]
pub struct Cipher {
    password: String,
    iterations: u32,
}

impl Cipher {
    pub fn new(password: &str, iterations: u32) -> Self {
        Self { password: password.to_owned(), iterations }
    }

    fn key(&self, salt: &[u8]) -> [u8; 32] {
        // mRemoteNG tiene solo il byte basso di ogni unità UTF-16 della password.
        let pw: Vec<u8> = self.password.encode_utf16().map(|c| c as u8).collect();
        pbkdf2::pbkdf2_hmac_array::<sha1::Sha1, 32>(&pw, salt, self.iterations)
    }

    pub fn encrypt(&self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let mut data = vec![0u8; SALT + NONCE];
        getrandom::fill(&mut data).expect("generatore casuale di sistema");
        let (salt, nonce) = data.split_at(SALT);
        let gcm = AesGcm::<Aes256, U16>::new(&self.key(salt).into());
        let body = gcm
            .encrypt(Nonce::from_slice(nonce), Payload { msg: text.as_bytes(), aad: salt })
            .expect("cifratura AES-GCM");
        data.extend(body);
        base64::engine::general_purpose::STANDARD.encode(data)
    }

    /// Formato: base64(salt[16] | nonce[16] | testo cifrato | tag[16]), con il salt come AAD.
    pub fn decrypt(&self, text: &str) -> Result<String, Error> {
        let text: String = text.split_whitespace().collect();
        if text.is_empty() {
            return Ok(String::new());
        }
        let data = base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(|_| Error::Other("Dato cifrato non valido (base64)".into()))?;
        if data.len() < SALT + NONCE + 16 {
            return other("Dato cifrato troppo corto");
        }
        let (salt, rest) = data.split_at(SALT);
        let (nonce, body) = rest.split_at(NONCE);
        let gcm = AesGcm::<Aes256, U16>::new(&self.key(salt).into());
        let plain = gcm
            .decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: salt })
            .map_err(|_| Error::WrongPassword)?;
        String::from_utf8(plain).map_err(|_| Error::Other("Testo decifrato non valido".into()))
    }
}

type Attrs = Vec<(String, String)>;

#[derive(Clone)]
pub struct Node {
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub is_folder: bool,
    pub expanded: bool,
    /// Tutti gli attributi, nell'ordine del file, anche quelli che non usiamo.
    attrs: Attrs,
    /// Elementi figli che non sono nodi (es. PluginData), riscritti tali e quali.
    extra: String,
}

pub struct Book {
    pub name: String,
    /// Gli indici restano validi per tutta la vita del Book; i nodi eliminati sono solo scollegati.
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    pub default_key: bool,
    /// La radice delle connessioni condivise da un server: nell'albero, ma non nel file.
    pub shared: Option<usize>,
    /// Password appena ricevute dal server, per il tempo di usarle.
    secrets: HashMap<usize, HashMap<String, String>>,
    root_attrs: Attrs,
    root_extra: String,
    full_encryption: bool,
    cipher: Cipher,
}

fn is_true(s: &str) -> bool {
    s.eq_ignore_ascii_case("true")
}

fn attrs_of(n: roxmltree::Node) -> Attrs {
    n.attributes()
        .filter(|a| a.namespace().is_none())
        .map(|a| (a.name().to_owned(), a.value().to_owned()))
        .collect()
}

fn extra_of(n: roxmltree::Node) -> String {
    n.children()
        .filter(|c| c.is_element() && c.tag_name().name() != "Node")
        .map(|c| &c.document().input_text()[c.range()])
        .collect()
}

fn lookup<'a>(attrs: &'a Attrs, key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

fn put(attrs: &mut Attrs, key: &str, value: String) {
    match attrs.iter_mut().find(|(k, _)| k == key) {
        Some(a) => a.1 = value,
        None => attrs.push((key.to_owned(), value)),
    }
}

/// Nome dell'attributo di ereditarietà: due non seguono la regola generale.
fn inherit_key(key: &str) -> String {
    let k = match key {
        "Descr" => "Description",
        "ConnectToConsole" => "UseConsoleSession",
        k => k,
    };
    format!("Inherit{k}")
}

fn escape(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            '\t' => out.push_str("&#x9;"),
            c => out.push(c),
        }
    }
}

fn write_attrs(out: &mut String, attrs: &Attrs) {
    for (k, v) in attrs {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        escape(out, v);
        out.push('"');
    }
}

fn new_id() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("generatore casuale di sistema");
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h: String = b.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// Attributi di una voce nuova, nello stesso formato scritto da mRemoteNG.
const DEFAULTS: &str = "Descr= Icon=mRemoteNG Panel=General Username= Domain= Password= Hostname= \
Protocol=RDP RdpVersion=highest PuttySession=Default_Settings Port=3389 ConnectToConsole=false \
UseCredSsp=true RenderingEngine=EdgeChromium RDPAuthenticationLevel=NoAuth RDPMinutesToIdleTimeout=0 \
RDPAlertIdleTimeout=false LoadBalanceInfo= Colors=Colors32Bit Resolution=FitToWindow AutomaticResize=true \
DisplayWallpaper=false DisplayThemes=true EnableFontSmoothing=true EnableDesktopComposition=false \
DisableFullWindowDrag=false DisableMenuAnimations=false DisableCursorShadow=false \
DisableCursorBlinking=false CacheBitmaps=true RedirectDiskDrives=None RedirectDiskDrivesCustom= \
RedirectPorts=false RedirectPrinters=false RedirectClipboard=true RedirectSmartCards=false \
RedirectSound=DoNotPlay SoundQuality=Dynamic RedirectAudioCapture=false RedirectKeys=true \
Connected=false PreExtApp= PostExtApp= MacAddress= UserField= ExtApp= VNCCompression=CompNone \
VNCEncoding=EncHextile VNCAuthMode=AuthVNC VNCProxyType=ProxyNone VNCProxyIP= VNCProxyPort=0 \
VNCProxyUsername= VNCProxyPassword= VNCColors=ColNormal VNCSmartSizeMode=SmartSAspect \
VNCViewOnly=false RDGatewayUsageMethod=Never RDGatewayHostname= RDGatewayUseConnectionCredentials=Yes \
RDGatewayUsername= RDGatewayPassword= RDGatewayDomain= ExternalCredentialProvider=None \
ExternalAddressProvider=None SSHOptions=";

impl Book {
    pub fn parse(xml: &str, password: Option<&str>) -> Result<Book, Error> {
        let xml = xml.trim_start_matches('\u{feff}');
        let doc = roxmltree::Document::parse(xml)
            .map_err(|e| Error::Other(format!("Il file non è un XML valido: {e}")))?;
        let root = doc.root_element();
        if root.tag_name().name() != "Connections" {
            return other("Non è un file di connessioni di mRemoteNG");
        }
        let version: f64 = root
            .attribute("ConfVersion")
            .and_then(|v| v.replace(',', ".").parse().ok())
            .unwrap_or(0.0);
        if !(2.6..=2.9).contains(&version) {
            return other(format!("Formato {version} non supportato (supportati: 2.6 - 2.9)"));
        }
        if root.attribute("KeyProtection") == Some("Dpapi") {
            return other("File protetto con DPAPI: non ancora supportato");
        }
        let engine = root.attribute("EncryptionEngine").unwrap_or("AES");
        let mode = root.attribute("BlockCipherMode").unwrap_or("GCM");
        if engine != "AES" || mode != "GCM" {
            return other(format!("Cifratura {engine}/{mode} non supportata (solo AES/GCM)"));
        }
        let iterations: u32 = root
            .attribute("KdfIterations")
            .and_then(|v| v.parse().ok())
            .filter(|n| (1000..=MAX_ITERATIONS).contains(n))
            .ok_or_else(|| Error::Other("KdfIterations non valido".into()))?;

        let cipher = Cipher::new(password.unwrap_or(DEFAULT_PASSWORD), iterations);
        let marker = cipher.decrypt(root.attribute("Protected").unwrap_or(""))?;
        if marker != "ThisIsNotProtected" && marker != "ThisIsProtected" {
            return other("Intestazione del file non riconosciuta");
        }

        let full_encryption = is_true(root.attribute("FullFileEncryption").unwrap_or(""));
        let mut book = Book {
            name: root.attribute("Name").unwrap_or("Connessioni").trim().to_owned(),
            nodes: Vec::new(),
            roots: Vec::new(),
            root_attrs: attrs_of(root),
            root_extra: extra_of(root),
            full_encryption,
            default_key: password.is_none(),
            shared: None,
            secrets: HashMap::new(),
            cipher,
        };
        if full_encryption {
            let inner = book.cipher.decrypt(root.text().unwrap_or(""))?;
            let wrapped = format!("<r xmlns:mrng=\"http://mremoteng.org\">{inner}</r>");
            let doc = roxmltree::Document::parse(&wrapped)
                .map_err(|e| Error::Other(format!("Contenuto decifrato non valido: {e}")))?;
            book.add_children(doc.root_element(), None);
        } else {
            book.add_children(root, None);
        }
        Ok(book)
    }

    fn add_children(&mut self, el: roxmltree::Node, parent: Option<usize>) {
        for n in el.children().filter(|n| n.tag_name().name() == "Node") {
            let is_folder = n.attribute("Type") == Some("Container");
            let me = self.link(
                Node {
                    parent,
                    children: Vec::new(),
                    is_folder,
                    expanded: is_true(n.attribute("Expanded").unwrap_or("")),
                    attrs: attrs_of(n),
                    extra: extra_of(n),
                },
                None,
            );
            if is_folder {
                self.add_children(n, Some(me));
            }
        }
    }

    /// Un libro senza file, per chi usa solo le connessioni condivise.
    pub fn empty() -> Book {
        const ITERATIONS: u32 = 10_000;
        let cipher = Cipher::new(DEFAULT_PASSWORD, ITERATIONS);
        let marker = cipher.encrypt("ThisIsNotProtected");
        let iterations = ITERATIONS.to_string();
        let root = [
            ("Name", "Connessioni"), ("Export", "false"), ("EncryptionEngine", "AES"), ("BlockCipherMode", "GCM"),
            ("KdfIterations", &iterations), ("FullFileEncryption", "false"), ("Protected", &marker), ("ConfVersion", "2.6"),
        ];
        Book {
            name: "Connessioni".into(),
            nodes: Vec::new(),
            roots: Vec::new(),
            default_key: true,
            shared: None,
            secrets: HashMap::new(),
            root_attrs: root.map(|(k, v)| (k.to_owned(), v.to_owned())).to_vec(),
            root_extra: String::new(),
            full_encryption: false,
            cipher,
        }
    }

    pub fn id(&self, i: usize) -> &str {
        lookup(&self.nodes[i].attrs, "Id").unwrap_or("")
    }

    pub fn attrs(&self, i: usize) -> impl Iterator<Item = (&str, &str)> {
        self.nodes[i].attrs.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub(crate) fn decrypt(&self, text: &str) -> Result<String, Error> {
        self.cipher.decrypt(text)
    }

    /// Sotto la radice condivisa, o lei stessa.
    pub fn is_shared(&self, i: usize) -> bool {
        self.shared.is_some_and(|r| self.is_inside(i, r))
    }

    /// La radice condivisa, creata se manca.
    pub(crate) fn shared_root(&mut self, name: &str) -> usize {
        let root = self.shared.unwrap_or_else(|| {
            self.nodes.push(Node { parent: None, children: Vec::new(), is_folder: true, expanded: true, attrs: Vec::new(), extra: String::new() });
            self.nodes.len() - 1
        });
        self.nodes[root].attrs = vec![("Name".into(), name.into())];
        self.shared = Some(root);
        root
    }

    pub(crate) fn put_shared(&mut self, known: Option<usize>, parent: usize, item: &crate::shared::Item) -> usize {
        let mut attrs: Attrs = item.attrs.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        put(&mut attrs, "Id", item.id.clone());
        let i = known.unwrap_or_else(|| {
            self.nodes.push(Node { parent: None, children: Vec::new(), is_folder: item.folder, expanded: false, attrs: Vec::new(), extra: String::new() });
            self.nodes.len() - 1
        });
        self.nodes[i].attrs = attrs;
        self.attach(i, Some(parent), None);
        i
    }

    /// Le password di un nodo condiviso, finché non si tolgono con un elenco vuoto.
    pub fn set_secret(&mut self, i: usize, all: HashMap<String, String>) {
        if all.is_empty() {
            self.secrets.remove(&i);
        } else {
            self.secrets.insert(i, all);
        }
    }

    /// Una copia di una voce del file dentro le condivise. I valori presi dalle cartelle che non la
    /// seguono diventano suoi.
    pub fn copy_to(&mut self, i: usize, parent: usize, after: Option<usize>) -> usize {
        let taken: Vec<(String, String)> = self
            .attrs(i)
            .filter_map(|(k, v)| crate::shared::inherited(k).filter(|_| is_true(v)))
            .map(|k| (k.to_owned(), self.get(i, k).to_owned()))
            .collect();
        let copy = self.copy_into(i, Some(parent), after);
        for (k, v) in taken {
            self.set(copy, &k, &v);
        }
        copy
    }

    /// Tutto ciò che va nel file, per accorgersi se è cambiato.
    pub fn local_state(&self) -> String {
        let mut out = String::new();
        self.roots.iter().for_each(|i| self.write_node(&mut out, *i, 0));
        out.replace(" Expanded=\"true\"", "").replace(" Expanded=\"false\"", "")
    }

    /// Riscrive l'intero documento.
    pub fn to_xml(&self) -> String {
        let nl = "\r\n";
        let mut body = String::new();
        for &i in &self.roots {
            self.write_node(&mut body, i, 1);
        }
        let mut out = format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>{nl}<mrng:Connections xmlns:mrng=\"http://mremoteng.org\"");
        write_attrs(&mut out, &self.root_attrs);
        out.push('>');
        if self.full_encryption {
            out.push_str(&self.cipher.encrypt(&body));
        } else {
            out.push_str(nl);
            out.push_str(&body);
        }
        out.push_str(&self.root_extra);
        out.push_str("</mrng:Connections>");
        out
    }

    fn write_node(&self, out: &mut String, i: usize, depth: usize) {
        let n = &self.nodes[i];
        let pad = "  ".repeat(depth);
        out.push_str(&pad);
        out.push_str("<Node");
        if n.is_folder {
            let mut attrs = n.attrs.clone();
            put(&mut attrs, "Expanded", n.expanded.to_string());
            write_attrs(out, &attrs);
        } else {
            write_attrs(out, &n.attrs);
        }
        if n.children.is_empty() && n.extra.is_empty() {
            out.push_str(" />\r\n");
            return;
        }
        out.push_str(">\r\n");
        if !n.extra.is_empty() {
            out.push_str(&format!("{pad}  {}\r\n", n.extra));
        }
        for &c in &n.children {
            self.write_node(out, c, depth + 1);
        }
        out.push_str(&format!("{pad}</Node>\r\n"));
    }

    pub fn siblings(&self, parent: Option<usize>) -> &Vec<usize> {
        parent.map_or(&self.roots, |p| &self.nodes[p].children)
    }

    fn siblings_mut(&mut self, parent: Option<usize>) -> &mut Vec<usize> {
        match parent {
            Some(p) => &mut self.nodes[p].children,
            None => &mut self.roots,
        }
    }

    /// Aggiunge un nodo dopo `after`, o in fondo alla sua cartella.
    fn link(&mut self, node: Node, after: Option<usize>) -> usize {
        let (me, parent) = (self.nodes.len(), node.parent);
        self.nodes.push(node);
        self.attach(me, parent, after);
        me
    }

    fn attach(&mut self, i: usize, parent: Option<usize>, after: Option<usize>) {
        self.nodes[i].parent = parent;
        let list = self.siblings_mut(parent);
        let pos = after.and_then(|a| list.iter().position(|x| *x == a)).map_or(list.len(), |p| p + 1);
        list.insert(pos, i);
    }

    /// Tutti i nodi collegati; ogni cartella precede i propri figli.
    pub fn order(&self) -> Vec<usize> {
        // Le condivise per ultime, come nell'albero.
        let mut stack: Vec<usize> = self.shared.into_iter().chain(self.roots.iter().rev().copied()).collect();
        let mut out = Vec::with_capacity(self.nodes.len());
        while let Some(i) = stack.pop() {
            out.push(i);
            stack.extend(self.nodes[i].children.iter().rev());
        }
        out
    }

    pub fn add(&mut self, parent: Option<usize>, is_folder: bool) -> usize {
        let name = if is_folder { "Nuova cartella" } else { "Nuova connessione" };
        let kind = if is_folder { "Container" } else { "Connection" };
        let mut attrs: Attrs = vec![("Name".into(), name.into()), ("Type".into(), kind.into())];
        if is_folder {
            attrs.push(("Expanded".into(), "true".into()));
        }
        attrs.push(("Id".into(), new_id()));
        attrs.extend(
            DEFAULTS.split_whitespace().filter_map(|d| d.split_once('=')).map(|(k, v)| (k.to_owned(), v.replace('_', " "))),
        );
        self.link(Node { parent, children: Vec::new(), is_folder, expanded: true, attrs, extra: String::new() }, None)
    }

    /// Copia un nodo con tutto il suo contenuto, subito dopo l'originale.
    pub fn duplicate(&mut self, i: usize) -> usize {
        let copy = self.copy_into(i, self.nodes[i].parent, Some(i));
        let name = format!("{} - copia", self.get(i, "Name"));
        self.set(copy, "Name", &name);
        copy
    }

    fn copy_into(&mut self, i: usize, parent: Option<usize>, after: Option<usize>) -> usize {
        let mut n = self.nodes[i].clone();
        let children = std::mem::take(&mut n.children);
        n.parent = parent;
        put(&mut n.attrs, "Id", new_id());
        let me = self.link(n, after);
        for c in children {
            self.copy_into(c, Some(me), None);
        }
        me
    }

    pub fn remove(&mut self, i: usize) {
        let parent = self.nodes[i].parent;
        self.siblings_mut(parent).retain(|x| *x != i);
    }

    pub fn is_inside(&self, i: usize, ancestor: usize) -> bool {
        std::iter::successors(Some(i), |n| self.nodes[*n].parent).any(|n| n == ancestor)
    }

    /// Sposta un nodo; `false` se finirebbe dentro sé stesso.
    pub fn move_to(&mut self, i: usize, parent: Option<usize>, after: Option<usize>) -> bool {
        if after == Some(i) || parent.is_some_and(|p| self.is_inside(p, i)) {
            return false;
        }
        self.remove(i);
        self.attach(i, parent, after);
        true
    }

    /// Sposta un nodo subito prima o subito dopo un altro, anche di un'altra cartella.
    pub fn move_beside(&mut self, i: usize, target: usize, before: bool) -> bool {
        if i == target || !self.move_to(i, self.nodes[target].parent, Some(target)) {
            return false;
        }
        if before {
            self.shift(i, true);
        }
        true
    }

    /// Scambia un nodo con quello sopra o sotto, nella stessa cartella; `false` se è già in cima o in fondo.
    pub fn shift(&mut self, i: usize, up: bool) -> bool {
        let list = self.siblings_mut(self.nodes[i].parent);
        let Some(at) = list.iter().position(|x| *x == i) else { return false };
        let to = if up { at.checked_sub(1) } else { Some(at + 1).filter(|t| *t < list.len()) };
        to.map(|t| list.swap(at, t)).is_some()
    }

    /// Ordina per nome, cartelle prima, anche nelle sottocartelle.
    pub fn sort(&mut self, parent: Option<usize>, descending: bool) {
        let mut list = self.siblings(parent).clone();
        list.sort_by_cached_key(|i| self.get(*i, "Name").to_lowercase());
        if descending {
            list.reverse();
        }
        list.sort_by_key(|i| !self.nodes[*i].is_folder);
        for &i in &list {
            self.sort(Some(i), descending); // sulle connessioni non fa nulla
        }
        *self.siblings_mut(parent) = list;
    }

    pub fn inherits(&self, i: usize, key: &str) -> bool {
        let n = &self.nodes[i];
        n.parent.is_some() && n.parent != self.shared && lookup(&n.attrs, &inherit_key(key)).is_some_and(is_true)
    }

    pub fn set_inherit(&mut self, i: usize, key: &str, on: bool) {
        let k = inherit_key(key);
        self.nodes[i].attrs.retain(|(a, _)| *a != k);
        if on {
            self.nodes[i].attrs.push((k, "true".into()));
        }
    }

    /// Valore di un attributo, risalendo alle cartelle se è ereditato (`InheritX="true"`).
    pub fn get(&self, mut i: usize, key: &str) -> &str {
        while self.inherits(i, key) {
            i = self.nodes[i].parent.unwrap();
        }
        lookup(&self.nodes[i].attrs, key).unwrap_or("")
    }

    /// Imposta un valore proprio, togliendo l'eventuale ereditarietà.
    pub fn set(&mut self, i: usize, key: &str, value: &str) {
        self.set_inherit(i, key, false);
        let clean = value.chars().filter(|c| !c.is_control()).collect();
        put(&mut self.nodes[i].attrs, key, clean);
    }

    pub fn set_password(&mut self, i: usize, password: &str) {
        let secret = self.cipher.encrypt(password);
        self.set(i, "Password", &secret);
    }

    pub fn flag(&self, i: usize, key: &str) -> bool {
        is_true(self.get(i, key))
    }

    pub fn port(&self, i: usize) -> Option<u16> {
        self.get(i, "Port").parse().ok().filter(|p| *p != 0)
    }

    /// Le password si decifrano solo al momento dell'uso.
    pub fn password(&self, i: usize) -> Result<String, Error> {
        self.secret(i, "Password")
    }

    pub fn secret(&self, i: usize, key: &str) -> Result<String, Error> {
        if let Some(v) = self.secrets.get(&i).and_then(|s| s.get(key)) {
            return Ok(v.clone());
        }
        match self.get(i, key) {
            v if v.starts_with('*') => other("La password è sul server"),
            v => self.cipher.decrypt(v),
        }
    }

    /// Nodi che contengono tutte le parole cercate, con le cartelle che portano a loro.
    /// Se corrisponde una cartella si vede tutto il suo contenuto.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let order = self.order();
        let mut paths = vec![String::new(); self.nodes.len()];
        let mut shown = vec![false; self.nodes.len()];
        for &i in &order {
            let n = &self.nodes[i];
            let mut path = n.parent.map_or(String::new(), |p| paths[p].clone());
            path.push('\n');
            path.push_str(&self.get(i, "Name").to_lowercase());
            let text = if n.is_folder {
                path.clone()
            } else {
                let more = ["Hostname", "Username", "Descr", "Protocol", "ExtApp"].map(|k| self.get(i, k));
                format!("{path}\n{}", more.join("\n").to_lowercase())
            };
            paths[i] = path;
            if words.iter().all(|w| text.contains(w)) {
                let mut cur = Some(i);
                while let Some(c) = cur.filter(|c| !shown[*c]) {
                    shown[c] = true;
                    cur = self.nodes[c].parent;
                }
            }
        }
        order.into_iter().filter(|i| shown[*i]).collect()
    }
}
