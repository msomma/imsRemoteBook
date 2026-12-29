//! `imsRemoteBook-server`: connessioni e password condivise, con utenti e permessi.

mod api;
mod model;
mod net;
mod plugins;
mod vault;

use std::{
    net::{IpAddr, Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::Arc,
};

use ims_remote_book::shared::PORT;
use model::{Admin, Data};
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};
use vault::{write_new, Vault};

const HELP: &str = "\
imsRemoteBook-server: connessioni e password condivise per imsRemoteBook

  imsRemoteBook-server [opzioni]                    avvia il server
  imsRemoteBook-server [opzioni] password UTENTE    dà una password nuova a un utente (a server fermo)

  --porta N         porta (predefinita 8443)
  --indirizzo IP    indirizzo su cui ascoltare (predefinito: tutti)
  --dati CARTELLA   dove tenere l'archivio cifrato e il registro
  --chiavi CARTELLA dove tenere le chiavi, da conservare anche altrove";

struct Options {
    port: u16,
    address: IpAddr,
    data: PathBuf,
    keys: PathBuf,
    reset: Option<String>,
}

fn options() -> Result<Options, String> {
    let dir = |vars: [&str; 2], sub: &str| {
        let base = std::env::var_os(vars[0]).filter(|v| !v.is_empty()).map(PathBuf::from);
        base.or_else(|| Some(PathBuf::from(std::env::var_os(vars[1])?).join(sub))).unwrap_or_default().join("imsRemoteBook-server")
    };
    let (data, keys) = if cfg!(windows) {
        (dir(["LOCALAPPDATA", "USERPROFILE"], "").join("dati"), dir(["APPDATA", "USERPROFILE"], "").join("chiavi"))
    } else {
        (dir(["XDG_DATA_HOME", "HOME"], ".local/share"), dir(["XDG_CONFIG_HOME", "HOME"], ".config"))
    };
    let mut o = Options { port: PORT, address: Ipv4Addr::UNSPECIFIED.into(), data, keys, reset: None };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("Manca il valore di {a}"));
        match a.as_str() {
            "--porta" => o.port = value()?.parse().map_err(|_| "Porta non valida")?,
            "--indirizzo" => o.address = value()?.parse().map_err(|_| "Indirizzo non valido")?,
            "--dati" => o.data = value()?.into(),
            "--chiavi" => o.keys = value()?.into(),
            "password" => o.reset = Some(value()?),
            "--aiuto" | "--help" | "-h" => {
                println!("{HELP}");
                std::process::exit(0);
            }
            _ => return Err(HELP.into()),
        }
    }
    Ok(o)
}

/// Una password da leggere e riscrivere: niente lettere che si confondono.
fn new_password() -> String {
    const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("generatore casuale di sistema");
    let all: Vec<char> = b.iter().map(|b| LETTERS[*b as usize % 32] as char).collect();
    all.chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

/// Il certificato fatto la prima volta: il programma lo riconosce dall'impronta.
fn certificate(keys: &Path) -> Result<(rustls::ServerConfig, String), String> {
    let (cert_file, key_file) = (keys.join("server.crt"), keys.join("server.key"));
    if !cert_file.exists() && !key_file.exists() {
        let made = rcgen::generate_simple_self_signed(["imsRemoteBook-server".to_owned(), "localhost".to_owned()]).map_err(|e| e.to_string())?;
        write_new(&key_file, &made.key_pair.serialize_pem())?;
        write_new(&cert_file, &made.cert.pem())?;
    }
    let cert = CertificateDer::from_pem_file(&cert_file).map_err(|e| format!("{}: {e}", cert_file.display()))?;
    let key = PrivateKeyDer::from_pem_file(&key_file).map_err(|e| format!("{}: {e}", key_file.display()))?;
    let print = Sha256::digest(&cert).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
    // Deprecato solo perché non ha algoritmi post-quantistici; l'alternativa vuole CMake e NASM su Windows.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(vec![cert], key)
        .map_err(|e| e.to_string())?;
    Ok((config, print))
}

fn set_password(vault: &Vault, data: &mut Data, name: &str) -> Result<String, String> {
    let password = new_password();
    let u = match data.user_named(name).cloned() {
        Some(u) => u,
        None if data.users.is_empty() => model::User { name: name.into(), admin: true, ..Default::default() },
        None => return Err(format!("Non c'è nessun utente \"{name}\"")),
    };
    data.admin(Admin::SaveUser { id: u.id, name: u.name, admin: u.admin, disabled: false, groups: u.groups, password: password.clone() }, &[], api::hash)?;
    vault.save(data)?;
    Ok(password)
}

fn run() -> Result<(), String> {
    let o = options()?;
    let (vault, found) = Vault::open(&o.data, &o.keys)?;
    let mut data = found.unwrap_or_default();
    if let Some(name) = o.reset {
        let password = set_password(&vault, &mut data, &name)?;
        println!("Password nuova di {name}: {password}\nAl primo accesso va cambiata.");
        return Ok(());
    }
    let (tls, print) = certificate(&o.keys)?;
    let listener = TcpListener::bind((o.address, o.port)).map_err(|e| format!("Porta {}: {e}", o.port))?;
    if data.users.is_empty() {
        let password = set_password(&vault, &mut data, "admin")?;
        println!("Primo avvio. Entra con:\n  utente    admin\n  password  {password}\nLa password compare solo adesso, e al primo accesso va cambiata.\n");
    }
    println!("In ascolto su {}:{}\nGestione utenti e permessi: https://localhost:{}/", o.address, o.port, o.port);
    println!("Impronta del certificato (deve coincidere con quella mostrata dal programma):\n  {print}");
    println!("Dati:   {}\nChiavi: {}\nConserva una copia delle chiavi in un altro posto: senza, i dati non si leggono più.", o.data.display(), o.keys.display());
    let dir = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("plugin-server"))).unwrap_or_default();
    let hosts = plugins::find(&dir);
    hosts.iter().for_each(|h| println!("Plugin: {}", h.name));
    let server = Arc::new(api::Server::new(vault, data, hosts));
    server.start_plugins();
    net::run(listener, tls, server);
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
