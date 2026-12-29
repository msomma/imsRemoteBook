#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod com;
#[cfg(windows)]
mod launch;
#[cfg(windows)]
mod plugin;
#[cfg(windows)]
mod rdp;
#[cfg(windows)]
mod remote;
#[cfg(windows)]
mod rustdesk;
#[cfg(windows)]
mod session;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod table;
#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("imsRemoteBook funziona solo su Windows.");
}
