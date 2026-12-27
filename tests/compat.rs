use rubrica::{confcons::{Book, Error}, plan, storage};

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
    b.sort(None);
    let r = Book::parse(&b.to_xml(), None).unwrap();
    assert_eq!(names(&r, ""), ["Clienti", "Archivio", "A & \"B\" <c>", "Cattivo", "Portale", "Archivio - copia", "A & \"B\" <c>", "Cattivo", "Portale", "Nuova connessione"]);
    assert_eq!(r.password(find(&r, "A & \"B\" <c>")).unwrap(), "nuova è");
    assert_eq!(b.get(new, "PuttySession"), "Default Settings");
    assert_ne!(b.get(copy, "Id"), b.get(arc, "Id"));
}

#[test]
fn salvataggio_con_copia() {
    let dir = std::env::temp_dir().join(format!("rubrica-test-{}", std::process::id()));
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

/// Prova su un file vero: `RUBRICA_FILE=... cargo test -- --ignored --nocapture`.
/// Stampa solo conteggi, mai nomi o credenziali.
#[test]
#[ignore]
fn file_reale() {
    let xml = std::fs::read_to_string(std::env::var("RUBRICA_FILE").unwrap()).unwrap();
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
        launch += match plan::kind(b.get(i, "Protocol")) {
            Some(plan::Kind::Rdp) => plan::mstsc_args(&b, i, false).is_ok() && plan::rdp_file(&b, i, None, "", false).is_ok(),
            Some(plan::Kind::Putty(_)) => plan::putty_args(&b, i, None).is_ok(),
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
