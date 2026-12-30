# imsRemoteBook

[Italiano](README.it.md)

Free and open source remote connection manager for Windows, written in Rust: RDP, SSH, WSL and
RustDesk in one place. It reads and writes mRemoteNG `confCons.xml` files, with the connection tree
and configuration on the left and sessions in tabs on the right.

The user interface is currently in Italian only.

## Features

- **RDP** in a tab, or full screen on all monitors through the Windows client.
- **SSH, Telnet, Rlogin, RAW** through PuTTY, inside a tab. PuTTY is not included: imsRemoteBook uses
  PuTTYNG if mRemoteNG is installed, otherwise PuTTY 0.77 or later. You can also place `PuTTYNG.exe`
  or `putty.exe` next to `imsRemoteBook.exe`.
- **WSL** in a tab, for any installed distribution.
- **RustDesk** in a tab, using the installed client, with your own server and key if you self-host and
  with the saved password. To keep several sessions in separate tabs, clear "Open connection in new
  tab" in RustDesk's General settings. RustDesk must not be running as administrator.
  Its full screen button works, and the session returns to its tab afterwards.
- **File transfer** with [WinSCP](https://winscp.net) for SSH, or with RustDesk.
- **Shared connections** (optional): `imsRemoteBook-server`, for Windows and Linux, lets a team share connections
  and passwords, with users, groups, per-folder permissions and an access log. They appear as a separate branch next
  to your own file. Passwords stay on the server and are fetched only when used. Setup guide, in Italian:
  [`server/LEGGIMI.md`](server/LEGGIMI.md). Use it on a local network or VPN, not on the open Internet.
- **Plugins**: programs in a `plugin` folder next to `imsRemoteBook.exe` add their own branch to the tree,
  next to your connections, with summary tabs and usage bars (protocol in `src/tree.rs`). The server has plugins too, with per-user permissions (`src/branch.rs`). Only put programs you trust there.
- **SSH keys** (`.ppk`), per connection or for a whole folder.
- **Reachability check**: automatic, manual or off, in general or per host and folder.
- Folders with inherited properties, search, drag and drop, sorting by name or by hand (Ctrl+Up/Down), and a sidebar you can move or hide.

## Your connection file

- Supported: format versions 2.6 to 2.9 with AES/GCM encryption, the default. DPAPI-protected files
  are not supported.
- Before every save, the previous version is copied next to the file (the last 20 are kept).
- Properties that imsRemoteBook does not show are left untouched.
- A `confCons.xml` without its own password is encrypted with a publicly known key: anyone who has the
  file can read its passwords. Never attach it to an issue.

Not supported: VNC, SSH tunnels between connections, and credentials from external services.

## Security

- No telemetry and no automatic updates. The program only contacts the servers in your file and,
  if you set one up, the shared server, whose certificate is checked before anything is sent. The
  reachability check opens and closes a TCP connection without sending anything, which may show up in
  server logs.
- Passwords are decrypted only when needed and never appear on a command line. PuTTY and WinSCP read
  them from a pipe restricted to your user, RustDesk gets them in a message to its window, the RDP control receives them in memory, and `mstsc` reads
  them from Windows Credential Manager, from which they are then removed.
- The executable is not signed yet, so Windows or your antivirus may flag it. Published releases are
  built by GitHub Actions from this source code, with SHA-256 checksums.

## Building

On Windows, with the Visual Studio C++ build tools: `cargo build --release`.

From Linux or WSL (Ubuntu/Debian):

```bash
sudo apt install gcc-mingw-w64-x86-64
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

The program is `target/x86_64-pc-windows-gnu/release/imsRemoteBook.exe`. Run the tests with
`cargo test --workspace`. Build the server with `cargo build --release -p ims-remote-book-server`, on Linux too.

## License

GPL-2.0-or-later, see `LICENSE`. This is an independent project, not affiliated with or endorsed by
mRemoteNG, PuTTY, WinSCP, RustDesk or Microsoft. Thanks to
[mRemoteNG](https://github.com/mRemoteNG/mRemoteNG) for the file format, the interface concept and the
icon style.
