"""Genera i file di prova (dati finti). Richiede `cryptography`."""
import base64, os, pathlib, sys
from hashlib import pbkdf2_hmac
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

OUT = pathlib.Path(sys.argv[1])
IT = 1000

def enc(text, pw):
    if not text: return ""
    salt, nonce = os.urandom(16), os.urandom(16)
    key = pbkdf2_hmac("sha1", pw.encode("latin1"), salt, IT, 32)
    return base64.b64encode(salt + nonce + AESGCM(key).encrypt(nonce, text.encode(), salt)).decode()

def nodes(pw):
    e = lambda t: enc(t, pw)
    return f'''<Node Name="Clienti" Type="Container" Expanded="true" Username="capo" Domain="AZIENDA" Password="{e("ereditata")}" Hostname="" Protocol="RDP" Port="3389">
  <Node Name="Server Uno" Type="Connection" Descr="" Username="admin" Domain="" Password="{e("pàss w0rd€")}" Hostname="127.0.0.1" Protocol="SSH2" Port="2222" PuttySession="Default Settings" SSHOptions="-L &quot;80:a b:80&quot; -N"><PluginData Id="x" /></Node>
  <Node Name="Desktop Due" Type="Connection" Descr="contabilità" Username="" Domain="" Password="" InheritUsername="true" InheritDomain="true" InheritPassword="true" Hostname="rdp.example.test" Protocol="RDP" Port="63389" ConnectToConsole="true" UseCredSsp="true" RDPAuthenticationLevel="NoAuth" Colors="Colors16Bit" Resolution="FitToWindow" RedirectClipboard="true" RedirectDiskDrives="Local" />
  <Node Name="Archivio" Type="Container" Expanded="false">
    <Node Name="Portale" Type="Connection" Hostname="www.example.test" Protocol="HTTPS" Port="443" />
    <Node Name="Cattivo" Type="Connection" Hostname="-proxycmd" Protocol="SSH2" Port="22" />
  </Node>
</Node>'''

def doc(pw, full):
    marker = "ThisIsNotProtected" if pw == "mR3m" else "ThisIsProtected"
    body = enc(nodes(pw), pw) if full else nodes(pw)
    return f'''<?xml version="1.0" encoding="utf-8"?>
<mrng:Connections xmlns:mrng="http://mremoteng.org" Name="Connessioni" Export="false" EncryptionEngine="AES" BlockCipherMode="GCM" KdfIterations="{IT}" FullFileEncryption="{str(full).lower()}" Protected="{enc(marker, pw)}" ConfVersion="2.9">{body}</mrng:Connections>'''

(OUT / "base.xml").write_text(doc("mR3m", False), encoding="utf-8")
(OUT / "protetto.xml").write_text(doc("segretò", True), encoding="utf-8")
