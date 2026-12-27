use ims_remote_book::{confcons::{Book, Error}, plan, props, storage};

const BASE: &str = include_str!("fixtures/base.xml");
const LOCKED: &str = include_str!("fixtures/protetto.xml");

fn find(b: &Book, name: &str) -> usize {
    b.order().into_iter().find(|i| b.get(*i, "Name") == name).unwrap()
}
fn names<'a>(b: &'a Book, q: &str) -> Vec<&'a str> {
    b.search(q).into_iter().map(|i| b.get(i, "Name")).collect()
}

#[test]
fn legge_albero_password_ed_ereditarieta() {
    let b = Book::parse(BASE, None).unwrap();
    assert_eq!((b.name.as_str(), b.nodes.len(), b.default_key), ("Connessioni", 6, true));
    assert_eq!(b.password(find(&b, "Server Uno")).unwrap(), "pàss w0rd€");
    let due = find(&b, "Desktop Due");
    assert_eq!(b.password(due).unwrap(), "ereditata");
    assert_eq!(plan::full_user(&b, due), "AZIENDA\\capo");
    assert_eq!(b.password(find(&b, "Portale")).unwrap(), "");
}

#[test]
fn file_protetto_e_cifrato_per_intero() {
    assert_eq!(Book::parse(LOCKED, None).err(), Some(Error::WrongPassword));
    assert_eq!(Book::parse(LOCKED, Some("no")).err(), Some(Error::WrongPassword));
    let b = Book::parse(LOCKED, Some("segretò")).unwrap();
    assert_eq!(b.nodes.len(), 6);
    assert_eq!(b.password(find(&b, "Server Uno")).unwrap(), "pàss w0rd€");
}

#[test]
fn errori_chiari() {
    for (from, to) in [("ConfVersion=\"2.9\"", "ConfVersion=\"3.0\""), ("\"GCM\"", "\"CCM\""), ("KdfIterations=\"1000\"", "KdfIterations=\"4000000000\"")] {
        assert!(matches!(Book::parse(&BASE.replace(from, to), None), Err(Error::Other(_))));
    }
    assert!(Book::parse("ciao", None).is_err());
}

#[test]
fn ricerca() {
    let b = Book::parse(BASE, None).unwrap();
    assert_eq!(names(&b, "").len(), 6);
    assert_eq!(names(&b, "PORTALE"), ["Clienti", "Archivio", "Portale"]);
    assert_eq!(names(&b, "archivio"), ["Clienti", "Archivio", "Portale", "Cattivo"]);
    assert_eq!(names(&b, "clienti contabilità"), ["Clienti", "Desktop Due"]);
    assert!(names(&b, "inesistente").is_empty());
}

#[test]
fn argomenti() {
    let b = Book::parse(BASE, None).unwrap();
    let a = plan::putty_args(&b, find(&b, "Server Uno"), Some("PIPE")).unwrap();
    assert_eq!(a, ["-load", "Default Settings", "-ssh", "-2", "-l", "admin", "-pwfile", "PIPE", "-L", "80:a b:80", "-N", "-P", "2222", "127.0.0.1"]);
    assert!(plan::putty_args(&b, find(&b, "Cattivo"), None).is_err());
    let due = find(&b, "Desktop Due");
    assert_eq!(plan::mstsc_args(&b, due, false).unwrap(), ["/v:rdp.example.test:63389", "/admin"]);
    assert_eq!(plan::mstsc_args(&b, due, true).unwrap(), ["/v:rdp.example.test:63389", "/admin", "/multimon"]);
    let multi = plan::rdp_file(&b, due, None, "", true).unwrap();
    assert!(multi.contains("screen mode id:i:2\r\nuse multimon:i:1\r\n") && !multi.contains("dynamic resolution"));
    let f = plan::rdp_file(&b, due, Some("AB"), "C:\\;", false).unwrap();
    for line in ["full address:s:rdp.example.test:63389", "username:s:AZIENDA\\capo", "administrative session:i:1",
        "authentication level:i:0", "session bpp:i:16", "redirectclipboard:i:1", "drivestoredirect:s:C:\\;", "password 51:b:AB"] {
        assert!(f.split("\r\n").any(|l| l == line), "manca {line}");
    }
    assert_eq!(plan::host_port("::1", Some(3389)), "[::1]:3389");
}

/// Riscrivere e rileggere deve dare gli stessi attributi, figli ed elementi sconosciuti.
fn same_content(a: &str, b: &str) {
    fn flat(xml: &str) -> Vec<(String, Vec<(String, String)>)> {
        roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).unwrap().descendants().filter(|n| n.is_element())
            .map(|n| (n.tag_name().name().into(), n.attributes().map(|a| (a.name().into(), a.value().into())).collect())).collect()
    }
    let (a, b) = (flat(a), flat(b));
    assert_eq!(a.len(), b.len());
    assert!(a == b, "il contenuto è cambiato");
}

#[test]
fn riscrittura_senza_perdite() {
    same_content(BASE, &Book::parse(BASE, None).unwrap().to_xml());
    let b = Book::parse(LOCKED, Some("segretò")).unwrap();
    let xml = b.to_xml();
    assert!(!xml.contains("Server Uno"));
    assert_eq!(names(&Book::parse(&xml, Some("segretò")).unwrap(), "uno"), ["Clienti", "Server Uno"]);
}

#[test]
fn modifiche() {
    let mut b = Book::parse(BASE, None).unwrap();
    let (cli, uno, due, arc) = (find(&b, "Clienti"), find(&b, "Server Uno"), find(&b, "Desktop Due"), find(&b, "Archivio"));
    b.set(uno, "Name", "A & \"B\" <c>");
    b.set_password(uno, "nuova è");
    b.set(due, "Username", "proprio");
    assert!(b.inherits(due, "Password") && !b.inherits(due, "Username"));
    b.set_inherit(uno, "ConnectToConsole", true);
    assert!(b.to_xml().contains("InheritUseConsoleSession=\"true\""));
    assert!(!b.move_to(cli, Some(arc), None));
    assert!(b.move_to(uno, Some(arc), None));
    let copy = b.duplicate(arc);
    let new = b.add(None, false);
    b.remove(due);
    b.sort(None, false);
    let r = Book::parse(&b.to_xml(), None).unwrap();
    assert_eq!(names(&r, ""), ["Clienti", "Archivio", "A & \"B\" <c>", "Cattivo", "Portale", "Archivio - copia", "A & \"B\" <c>", "Cattivo", "Portale", "Nuova connessione"]);
    assert_eq!(r.password(find(&r, "A & \"B\" <c>")).unwrap(), "nuova è");
    assert_eq!(b.get(new, "PuttySession"), "Default Settings");
    assert_ne!(b.get(copy, "Id"), b.get(arc, "Id"));
}

#[test]
fn ordine() {
    let mut b = Book::parse(BASE, None).unwrap();
    let (cli, uno, due, arc) = (find(&b, "Clienti"), find(&b, "Server Uno"), find(&b, "Desktop Due"), find(&b, "Archivio"));
    let order = |b: &Book| b.siblings(Some(cli)).clone();
    assert_eq!(order(&b), [uno, due, arc]);
    // Su e giù, fermandosi ai bordi.
    assert!(!b.shift(uno, true) && b.shift(uno, false) && order(&b) == [due, uno, arc]);
    assert!(!b.shift(arc, false) && b.shift(arc, true) && order(&b) == [due, arc, uno]);
    // Trascinati fra due voci, anche venendo da un'altra cartella.
    assert!(b.move_beside(uno, due, true) && order(&b) == [uno, due, arc]);
    assert!(b.move_beside(uno, due, false) && order(&b) == [due, uno, arc]);
    let portale = find(&b, "Portale");
    assert!(b.move_beside(portale, due, true) && order(&b) == [portale, due, uno, arc]);
    assert!(!b.move_beside(cli, portale, true) && !b.move_beside(due, due, true));
    // Per nome nei due versi, con le cartelle sempre prima.
    b.sort(Some(cli), true);
    assert_eq!(order(&b), [arc, uno, portale, due]);
    b.sort(Some(cli), false);
    assert_eq!(order(&b), [arc, due, portale, uno]);
    assert_eq!(names(&Book::parse(&b.to_xml(), None).unwrap(), ""), ["Clienti", "Archivio", "Cattivo", "Desktop Due", "Portale", "Server Uno"]);
}

#[test]
fn salvataggio_con_copia() {
    let dir = std::env::temp_dir().join(format!("imsRemoteBook-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("conf.xml");
    std::fs::write(&f, "uno").unwrap();
    for n in 0..storage::KEEP + 5 {
        storage::save(&f, &format!("v{n}")).unwrap();
    }
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(files.len(), storage::KEEP + 1, "{files:?}");
    assert_eq!(std::fs::read_to_string(&f).unwrap(), format!("v{}", storage::KEEP + 4));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Prova su un file vero: `CONFCONS_FILE=... cargo test -- --ignored --nocapture`.
/// Stampa solo conteggi, mai nomi o credenziali.
#[test]
#[ignore]
fn file_reale() {
    let xml = std::fs::read_to_string(std::env::var("CONFCONS_FILE").unwrap()).unwrap();
    let b = Book::parse(&xml, None).unwrap_or_else(|e| panic!("{e}"));
    let (mut ok, mut empty, mut bad, mut launch, mut no_host) = (0, 0, 0, 0, 0);
    same_content(&xml, &b.to_xml());
    for i in b.order().into_iter().filter(|i| !b.nodes[*i].is_folder) {
        match b.password(i) {
            Ok(p) if p.is_empty() => empty += 1,
            Ok(_) => ok += 1,
            Err(_) => bad += 1,
        }
        if b.get(i, "Hostname").is_empty() {
            no_host += 1;
            continue;
        }
        launch += match plan::kind_of(&b, i) {
            Some(plan::Kind::Rdp) => plan::mstsc_args(&b, i, false).is_ok() && plan::rdp_file(&b, i, None, "", false).is_ok(),
            Some(plan::Kind::Putty(_)) => plan::putty_args(&b, i, None).is_ok(),
            Some(plan::Kind::Wsl) => plan::wsl_args(&b, i).is_ok(),
            Some(plan::Kind::RustDesk) => plan::rustdesk_uri(&b, i, false, "").is_ok(),
            Some(plan::Kind::Web(_)) => plan::host(&b, i).is_ok(),
            None => false,
        } as usize;
    }
    println!("password decifrate {ok}, vuote {empty}, errori {bad}; avviabili {launch}, senza host {no_host}");
    assert_eq!((bad, launch), (0, ok + empty - no_host));
}

#[test]
fn versione_uguale_ovunque() {
    let v = env!("CARGO_PKG_VERSION");
    let commas = v.replace('.', ",");
    let rc = include_str!("../res/app.rc");
    for s in [format!("FILEVERSION {commas},0"), format!("PRODUCTVERSION {commas},0"), format!("\"FileVersion\", \"{v}\""), format!("\"ProductVersion\", \"{v}\"")] {
        assert!(rc.contains(&s), "manca in app.rc: {s}");
    }
    assert!(include_str!("../res/app.manifest").contains(&format!("version=\"{v}.0\"")));
}

const PPK: &str = "PuTTY-User-Key-File-3: ssh-ed25519\r\nEncryption: none\r\nComment: prova\r\nPublic-Lines: 2\r\nAAAAC3Nza\r\nC1lZDI1+/=\r\nPrivate-Lines: 1\r\nsegreto\r\n";

#[test]
fn chiave_ssh() {
    let key = props::PROPS.iter().find(|p| p.key == props::SSH_KEY).unwrap();
    let mut b = Book::parse(BASE, None).unwrap();
    let uno = find(&b, "Server Uno");
    assert!(props::apply(&mut b, uno, key, "C:\\le mie\\k.ppk").unwrap());
    // Le altre opzioni restano, e PuTTY riceve la chiave come un solo argomento.
    assert_eq!(b.get(uno, "SSHOptions"), "-i \"C:\\le mie\\k.ppk\" -L \"80:a b:80\" -N");
    let a = plan::putty_args(&b, uno, None).unwrap();
    assert!(a.windows(2).any(|w| w == ["-i", "C:\\le mie\\k.ppk"]) && a.contains(&"80:a b:80".to_string()));
    assert!(!props::apply(&mut b, uno, key, "C:\\le mie\\k.ppk").unwrap());
    assert!(props::apply(&mut b, uno, key, "").unwrap());
    assert_eq!(b.get(uno, "SSHOptions"), "-L \"80:a b:80\" -N");

    // Impostata sulla cartella e fatta ereditare.
    let folder = find(&b, "Clienti");
    props::apply(&mut b, folder, key, "C:\\k.ppk").unwrap();
    assert_eq!(props::inherit_all(&mut b, folder, key), 2);
    assert_eq!(plan::ssh_key(&b, uno).as_deref(), Some("C:\\k.ppk"));
    assert_eq!(plan::ssh_key(&b, find(&b, "Cattivo")).as_deref(), Some("C:\\k.ppk"));
    let again = Book::parse(&b.to_xml(), None).unwrap();
    assert_eq!(plan::ssh_key(&again, find(&again, "Server Uno")).as_deref(), Some("C:\\k.ppk"));

    let c = plan::authorize_command(PPK).unwrap();
    assert!(c.contains("'ssh-ed25519 AAAAC3NzaC1lZDI1+/= imsRemoteBook'") && !c.contains("segreto"));
    assert!(plan::authorize_command(&PPK.replace("AAAAC3Nza", "';rm -rf ~;'")).is_err());
}

#[test]
fn winscp_wsl_e_controllo() {
    let mut b = Book::parse(BASE, None).unwrap();
    let (uno, due) = (find(&b, "Server Uno"), find(&b, "Desktop Due"));
    assert_eq!(plan::winscp_args(&b, uno, Some("PIPE")).unwrap(), ["sftp://127.0.0.1:2222/", "/newinstance", "/username=admin", "/password=PIPE", "/passwordsfromfiles"]);
    assert!(plan::winscp_args(&b, due, None).is_err());
    assert_eq!(plan::probe_target(&b, due), Some(("rdp.example.test".into(), 63389)));
    assert_eq!(plan::probe_target(&b, find(&b, "Clienti")), None);
    b.set(uno, "Protocol", "WSL");
    b.set(uno, "Hostname", "Ubuntu-24.04");
    assert_eq!(plan::wsl_args(&b, uno).unwrap(), ["-d", "Ubuntu-24.04", "-u", "admin", "--cd", "~"]);
    assert_eq!(plan::probe_target(&b, uno), None);
    b.set(uno, "Hostname", "");
    b.set(uno, "Username", "");
    assert_eq!(plan::wsl_args(&b, uno).unwrap(), ["--cd", "~"]);
    b.set(uno, "Hostname", "--shutdown");
    assert!(plan::wsl_args(&b, uno).is_err());
}

#[test]
fn server_che_rispondono() {
    let open = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (a, z) = (("127.0.0.1".to_string(), open.local_addr().unwrap().port()), ("127.0.0.1".to_string(), closed));
    let mut c = ims_remote_book::check::Checker::default();
    c.start([a.clone(), a.clone(), z.clone()]);
    for _ in 0..100 {
        c.collect();
        if c.state.len() == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!((c.state[&a], c.state[&z]), (true, false));
}

fn rd(b: &Book, i: usize) -> String {
    plan::rustdesk_uri(b, i, false, "").unwrap().0.replace("rustdesk://connect/", "")
}

#[test]
fn rustdesk() {
    let protocol = props::PROPS.iter().find(|p| p.key == "Protocol").unwrap();
    let mut b = Book::parse(BASE, None).unwrap();
    let (uno, folder) = (find(&b, "Server Uno"), find(&b, "Clienti"));
    assert!(props::apply(&mut b, uno, protocol, "RustDesk").unwrap());
    assert!(!props::apply(&mut b, uno, protocol, "RustDesk").unwrap());
    b.set(uno, "Hostname", "123 456 789");
    // Nel file resta un protocollo che mRemoteNG conosce.
    let mut b = Book::parse(&b.to_xml(), None).unwrap();
    assert_eq!((b.get(uno, "Protocol"), b.get(uno, "ExtApp"), protocol.display(&b, uno).as_str()), ("IntApp", "RustDesk", "RustDesk"));
    assert_eq!(plan::rustdesk_uri(&b, uno, false, "").unwrap(), ("rustdesk://connect/123456789@public".into(), "123456789@public".into()));
    assert_eq!(plan::rustdesk_uri(&b, uno, true, "a&b+c€").unwrap().0, "rustdesk://file-transfer/123456789@public?password=a%26b%2Bc%E2%82%AC");
    assert_eq!(plan::probe_target(&b, uno), None);
    let shown: Vec<&str> = props::PROPS.iter().filter(|p| p.applies(&b, uno)).map(|p| p.label(&b, uno)).collect();
    assert_eq!(shown, ["Nome", "Descrizione", "Tipo Protocollo", "ID RustDesk", "Password", "Server RustDesk", "Chiave del server"]);
    for bad in ["", "--password", "1 & calc", "1\"2"] {
        b.set(uno, "Hostname", bad);
        assert!(plan::check_address(&b, uno).is_err(), "{bad}");
    }
    // Un'altra applicazione esterna non è RustDesk.
    b.set(uno, "ExtApp", "Altro");
    assert_eq!(plan::kind_of(&b, uno), None);
    // Ereditato dalla cartella, e poi tolto.
    b.set(uno, "ExtApp", "");
    props::apply(&mut b, folder, protocol, "RustDesk").unwrap();
    b.set_inherit(uno, "Protocol", true);
    assert_eq!(plan::kind_of(&b, uno), Some(plan::Kind::RustDesk));
    props::apply(&mut b, uno, protocol, "SSH2").unwrap();
    assert!(plan::is_ssh(&b, uno));
}

#[test]
fn server_rustdesk() {
    let prop = |label: &str| props::PROPS.iter().find(|p| p.label == label).unwrap();
    let (protocol, server, key) = (prop("Tipo Protocollo"), prop("Server RustDesk"), prop("Chiave del server"));
    let mut b = Book::parse(BASE, None).unwrap();
    let (uno, due, folder) = (find(&b, "Server Uno"), find(&b, "Desktop Due"), find(&b, "Clienti"));
    b.set(uno, "Hostname", "123456789");
    props::apply(&mut b, uno, protocol, "RustDesk").unwrap();
    assert_eq!(rd(&b, uno), "123456789@public");
    // In qualunque ordine si scrivano.
    props::apply(&mut b, uno, key, "Abc+/123=").unwrap();
    props::apply(&mut b, uno, server, " https://rd.example.test/ ").unwrap();
    assert_eq!(rd(&b, uno), "123456789@rd.example.test?key=Abc%2B%2F123%3D");
    assert!(props::apply(&mut b, uno, server, "a b").is_err() && props::apply(&mut b, uno, key, "a&b").is_err());
    // Alla seconda basta il server: la chiave è già nota, e se cambia vale per entrambe.
    b.set(due, "Hostname", "987");
    props::apply(&mut b, due, protocol, "RustDesk").unwrap();
    assert_eq!((server.display(&b, due).as_str(), rd(&b, due).as_str()), ("Pubblico", "987@public"));
    props::apply(&mut b, due, server, "RD.example.test").unwrap();
    assert_eq!(key.value(&b, due), "Abc+/123=");
    props::apply(&mut b, due, key, "Nuova=").unwrap();
    assert_eq!(rd(&b, uno), "123456789@RD.example.test?key=Nuova%3D");
    // Un altro server non eredita la chiave del primo; un IP o un server nell'ID hanno la precedenza.
    props::apply(&mut b, due, server, "altro.test").unwrap();
    assert_eq!(rd(&b, due), "987@altro.test");
    for direct in ["987@terzo.test", "10.0.0.5", "pc.test:21118"] {
        b.set(due, "Hostname", direct);
        assert_eq!(rd(&b, due), direct);
    }
    // Dalla cartella, se lì è impostato.
    props::apply(&mut b, folder, server, "cartella.test").unwrap();
    b.set(due, "Hostname", "987");
    b.set(due, "UserField", "");
    props::apply(&mut b, due, protocol, "RDP").unwrap();
    props::apply(&mut b, due, protocol, "RustDesk").unwrap();
    assert!(b.inherits(due, "UserField"));
    let b = Book::parse(&b.to_xml(), None).unwrap();
    assert_eq!(rd(&b, due), "987@cartella.test");
    let mut b = b;
    props::apply(&mut b, due, server, "").unwrap();
    assert_eq!(rd(&b, due), "987@public");
}

#[test]
fn controllo_per_singolo_host() {
    use plan::CheckMode::{Auto, Manual, Off};
    let check = props::PROPS.iter().find(|p| p.key == plan::CHECK).unwrap();
    let mut b = Book::parse(BASE, None).unwrap();
    let (uno, due, folder) = (find(&b, "Server Uno"), find(&b, "Desktop Due"), find(&b, "Clienti"));
    assert_eq!((plan::check_mode(&b, uno, Auto), check.display(&b, uno).as_str()), (Auto, "Predefinito"));
    assert!(props::apply(&mut b, uno, check, "manuale").unwrap());
    let mut b = Book::parse(&b.to_xml(), None).unwrap();
    assert_eq!((plan::check_mode(&b, uno, Auto), plan::check_mode(&b, due, Auto)), (Manual, Auto));
    // La cartella vale per tutto il contenuto, tranne dove è scelto diversamente.
    props::apply(&mut b, folder, check, "off").unwrap();
    assert_eq!((plan::check_mode(&b, uno, Auto), plan::check_mode(&b, due, Auto)), (Manual, Off));
    assert!(check.from_folder(&b, due) && !check.from_folder(&b, uno));
    props::apply(&mut b, uno, check, "").unwrap();
    assert_eq!(check.display(&b, uno), "Disattivato");
    // Una connessione può restare automatica se il resto è manuale; il disattivato generale vince.
    props::apply(&mut b, due, check, "auto").unwrap();
    assert_eq!((plan::check_mode(&b, due, Manual), plan::check_mode(&b, due, Off)), (Auto, Off));
}
