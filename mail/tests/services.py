"""Private Online Accounts, IMAP and SMTP fixtures. No delivery or forwarding."""
import base64
import os
import shlex
import socketserver
import ssl
import threading
from email.message import EmailMessage
from email.policy import SMTP
from pathlib import Path

from gi.repository import GLib, Gio

IDENTITY = "casey@example.test"
ROOT = "/org/gnome/OnlineAccounts"
PATH = ROOT + "/Accounts/test"
GOA = "org.gnome.OnlineAccounts"
FOLDERS = ["INBOX", "Archive", "Travel"]
TLS = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
TLS.load_cert_chain("cert.pem", "key.pem")
STARTTLS = os.environ.get("TEST_STARTTLS") == "1"
OAUTH = os.environ.get("TEST_OAUTH") == "1"
TEST_AUTH = b"user=casey@example.test\x01auth=Bearer example-token\x01\x01"


def example(number):
    sender, subject = [
        ("Mira Jensen", "A weekend on the coast"),
        ("Noah Reyes", "Your prints are ready"),
        ("Evelyn Park", "Rehearsal on Thursday"),
        ("The Studio", "September reading list"),
        ("Alex Chen", "A few notes from the workshop"),
        ("Sofie Lund", "Lunch next week?"),
    ][(41-number) % 6]
    msg = EmailMessage(policy=SMTP)
    msg["From"] = f"{sender} <{sender.split()[0].lower()}@example.test>"
    msg["To"] = IDENTITY
    if number == 41:
        msg["Cc"] = "Noah Reyes <noah@example.test>, Evelyn Park <evelyn@example.test>"
    msg["Date"] = f"{(41+number) % 28 + 1} Sep 2026 10:28:00 +0000"
    msg["Subject"] = "Oldest postcard" if number == 1 else subject
    msg["Message-ID"] = f"<post-{number}@example.test>"
    msg.set_content("Hi Casey,\n\nThe ferry leaves at nine on Saturday. Shall we meet by "
                    "the blue benches at the end of the pier?\n\nI’ve attached the timetable. "
                    "We can take the late boat back if the weather holds.\n\nSee you soon,\nMira")
    if number == 41:
        msg.add_attachment(b"09:00\n18:45\n", maintype="text", subtype="plain",
                           filename="Timetable.txt")
    return msg.as_bytes()


messages = {i: example(i) for i in range(1, 42)}
flags = {i: (set() if i % 3 == 2 else {r"\Seen"}) for i in messages}
flags[40].add(r"\Flagged")
Path("weekend.eml").write_bytes(messages[41])
invitation = EmailMessage(policy=SMTP)
invitation["From"] = "Workshop Team <team@example.test>"
invitation["To"] = IDENTITY
invitation["Subject"] = "Your workshop invitation"
invitation.set_content(
    '<p>Hi Casey,</p><p>Please <a href="mailto:team@example.test?subject=Attending">'
    'confirm your seat</a>.</p><p><a href="https://example.test/workshop">Details</a></p>'
    '<img src="https://tracker.test/pixel">', subtype="html")
Path("invitation.eml").write_bytes(invitation.as_bytes())


class Handler(socketserver.StreamRequestHandler):
    def send(self, line):
        self.wfile.write(line.encode() + b"\r\n")

    def upgrade(self):
        self.finish()
        self.request = TLS.wrap_socket(self.request, server_side=True)
        self.setup()


class IMAP(Handler):
    def handle(self):
        if Path("stall").exists():
            Path("waiting").touch()
            self.rfile.read(1)
            Path("stopped").touch()
            return
        self.send("* OK Test server")
        if STARTTLS:
            tag, cmd = self.rfile.readline().decode().split()
            assert cmd == "CAPABILITY"
            self.send("* CAPABILITY IMAP4rev1 STARTTLS")
            self.send(f"{tag} OK Available")
            tag, cmd = self.rfile.readline().decode().split()
            assert cmd == "STARTTLS"
            self.send(f"{tag} OK Upgrade")
            self.upgrade()
        for raw in self.rfile:
            tag, cmd, *args = raw.decode().strip().split()
            if cmd == "LOGIN":
                assert not OAUTH
                assert [v.strip('"') for v in args] == [IDENTITY, "imap-test"]
            elif cmd == "AUTHENTICATE":
                assert OAUTH and args == ["XOAUTH2"]
                self.send("+ ")
                assert base64.b64decode(self.rfile.readline()) == TEST_AUTH
            elif os.environ.get("SCENARIO") == "filing":
                self.filing(raw.decode().strip())
                continue
            elif cmd == "LIST":
                for folder in FOLDERS:
                    self.send(f'* LIST () "/" "{folder}"')
            elif cmd in ("SELECT", "EXAMINE"):
                folder = args[0].strip('"')
                assert folder in FOLDERS
                self.send(r"* FLAGS (\Seen \Flagged)")
                count = 81 if Path("arrival").exists() else 41
                self.send(f"* {count} EXISTS" if folder == "INBOX" else "* 0 EXISTS")
                validity = 567 if Path("changed").exists() else 123
                self.send(f"* OK [UIDVALIDITY {validity}] Valid")
                Path("folder").write_text(folder)
            elif cmd == "UID" and args[0] == "SEARCH":
                assert args[1:3] == ["OR", "FROM"] and args[4] == "SUBJECT" and args[3] == args[5]
                query = args[3].strip('"').lower()
                hits = [str(100+i) for i, data in messages.items()
                        if any(query.encode() in line.lower() for line in data.splitlines()
                               if line.startswith((b"From:", b"Subject:")))]
                self.send(("* SEARCH " + " ".join(hits)).rstrip())
                Path("search").write_text(query)
            elif cmd == "FETCH" or cmd == "UID" and b"BODY.PEEK[HEADER]" in raw:
                assert b"BODY.PEEK[HEADER]" in raw
                if cmd == "FETCH":
                    start, end = map(int, args[0].split(":"))
                    indices = range(start, end + 1)
                else:
                    indices = [int(uid)-100 for uid in args[1].split(",")]
                for i in indices:
                    data = messages[i] if i in messages else example(i)
                    head = data.split(b"\r\n\r\n")[0] + b"\r\n\r\n"
                    self.send(f"* {i} FETCH (UID {100+i} FLAGS ({' '.join(flags.get(i, []))}) "
                              f"RFC822.SIZE {len(data)} BODY[HEADER]<0> {{{len(head)}}}")
                    self.wfile.write(head + b")\r\n")
                if cmd == "FETCH":
                    Path("range").write_text(args[0])
                else:
                    Path("hits").write_text(args[1])
            elif cmd == "UID":
                i = int(args[1])-100
                if args[0] == "FETCH":
                    if args[2:] == ["(UID", "FLAGS)"]:
                        self.send(f"* {i} FETCH (UID {100+i} FLAGS ({' '.join(flags[i])}))")
                        self.send(f"{tag} OK UID complete")
                        Path("verified").touch()
                        continue
                    assert b"BODY.PEEK[]" in raw
                    if i == 40 and Path("slow").exists():
                        Path("fetching").touch()
                        self.rfile.read(1)
                        Path("interrupted").touch()
                        return
                    self.send(f"* {i} FETCH (UID {100+i} BODY[]<0> {{{len(messages[i])}}}")
                    self.wfile.write(messages[i] + b")\r\n")
                    Path("opened").write_text(str(i))
                else:
                    assert args[0] == "STORE"
                    flag = args[3].strip("()")
                    assert flag in (r"\Seen", r"\Flagged")
                    (flags[i].add if args[2].startswith("+") else flags[i].discard)(flag)
                    if not Path("omit").exists():
                        self.send(f"* {i} FETCH (UID {100+i} FLAGS ({' '.join(flags[i])}))")
                    Path("flags").write_text(" ".join(sorted(flags[i])))
                    Path("flagged-id").write_text(str(i))
            elif cmd == "LOGOUT":
                self.send("* BYE")
            else:
                raise RuntimeError("Unexpected IMAP command")
            self.send(f"{tag} OK {cmd} complete")
            if cmd == "LOGOUT":
                return

    boxes = {"INBOX": {140: 40, 141: 41}, "My Trips": {}, "Arkiv": {}, "Papirkurv": {}}
    uid = 200

    def filing(self, raw):
        tag, cmd, *args = shlex.split(raw)
        if cmd == "CAPABILITY":
            caps = "UIDPLUS" if Path("legacy").exists() else "MOVE UIDPLUS"
            if Path("unsupported").exists():
                caps = ""
                Path("no-move").touch()
            self.send(f"* CAPABILITY IMAP4rev1 {caps}")
        elif cmd == "LIST":
            for name in self.boxes:
                role = {"Arkiv": r"\Archive", "Papirkurv": r"\Trash"}.get(name, "")
                self.send(f'* LIST ({role}) "/" "{name}"')
        elif cmd in ("SELECT", "EXAMINE"):
            self.folder = args[0]
            if Path("new").exists():
                self.boxes["INBOX"][900] = 39
            if Path("external").exists():
                self.boxes["INBOX"].pop(900, None)
                Path("deleted-elsewhere").touch()
            self.send(f"* {len(self.boxes[self.folder])} EXISTS")
            validity = 999 if Path("replaced").exists() else 123
            if validity == 999 and self.folder == "My Trips" and cmd == "SELECT":
                Path("checked-validity").touch()
            self.send(f"* OK [UIDVALIDITY {validity}] Valid")
        elif cmd == "FETCH":
            rows = self.boxes[self.folder]
            for seq, (uid, number) in enumerate(rows.items(), 1):
                data = messages[number]
                head = data.split(b"\r\n\r\n")[0] + b"\r\n\r\n"
                self.send(f"* {seq} FETCH (UID {uid} FLAGS () RFC822.SIZE {len(data)} "
                          f"BODY[HEADER]<0> {{{len(head)}}}")
                self.wfile.write(head + b")\r\n")
            Path("rows").write_text(",".join(map(str, rows)))
        elif cmd == "UID":
            verb, num, *params = args
            uid = int(num)
            rows = self.boxes[self.folder]
            seq = list(rows).index(uid) + 1 if uid in rows else None
            if verb == "FETCH":
                if seq and "BODY.PEEK" in raw:
                    data = messages[rows[uid]]
                    self.send(f"* {seq} FETCH (UID {uid} BODY[]<0> {{{len(data)}}}")
                    self.wfile.write(data + b")\r\n")
                    Path("opened").write_text(num)
                elif seq:
                    self.send(f"* {seq} FETCH (UID {uid} FLAGS ())")
            elif verb in ("MOVE", "COPY"):
                if Path("deny").exists():
                    Path("denied").touch()
                    self.send(f"{tag} NO Read only")
                    return
                dest, = params
                IMAP.uid += 1
                self.boxes[dest][IMAP.uid] = rows[uid]
                receipt = f"[COPYUID 123 {uid} {IMAP.uid}] copied"
                Path("moved").write_text(f"{self.folder}:{uid}:{dest}:{IMAP.uid}")
                if verb == "COPY":
                    if Path("no-receipt").exists():
                        self.send(f"{tag} OK copied")
                        return
                    self.send(f"{tag} OK {receipt}")
                    return
                self.send(f"* OK {receipt}")
                del rows[uid]
                self.send(f"* {seq} EXPUNGE")
            elif verb == "STORE":
                assert "+FLAGS.SILENT" in raw and r"\Deleted" in raw
                self.deleting = uid
            elif verb == "EXPUNGE":
                assert uid == self.deleting
                del rows[uid]
                self.send(f"* {seq} EXPUNGE")
                Path("removed").write_text(num)
            else:
                raise RuntimeError("Unexpected UID command")
        else:
            raise RuntimeError("Unexpected filing command")
        self.send(f"{tag} OK complete")


class SMTPServer(Handler):
    def handle(self):
        self.send("220 localhost ESMTP")
        if STARTTLS:
            assert self.rfile.readline().startswith(b"EHLO ")
            self.send("250-localhost")
            self.send("250 STARTTLS")
            assert self.rfile.readline().strip() == b"STARTTLS"
            self.send("220 Ready for TLS")
            self.upgrade()
        for raw in self.rfile:
            cmd, *args = raw.decode().strip().split()
            if cmd == "EHLO":
                self.send("250-localhost")
                self.send("250 AUTH XOAUTH2" if OAUTH else "250 AUTH PLAIN")
            elif cmd == "AUTH":
                expected = TEST_AUTH if OAUTH else b"\0casey@example.test\0smtp-test"
                assert base64.b64decode(args[1]) == expected
                self.send("235 2.7.0 Authenticated")
            elif cmd == "MAIL":
                recipients = []
                self.send("250 OK")
            elif cmd == "RCPT":
                recipients.append(args[0].removeprefix("TO:").strip("<>"))
                self.send("250 OK")
            elif cmd == "DATA":
                self.send("354 Ready")
                data = bytearray()
                for line in self.rfile:
                    if line == b".\r\n":
                        break
                    data.extend(line)
                if Path("reject").exists():
                    Path("rejected").touch()
                    self.send("550 Rejected")
                else:
                    Path("envelope").write_text("\n".join(recipients))
                    Path("received.eml").write_bytes(data)
                    self.send("250 Accepted")
            elif cmd == "QUIT":
                self.send("221 Bye")
                return
            else:
                raise RuntimeError("Unexpected SMTP command")


def server(handler):
    service = socketserver.ThreadingTCPServer(("127.0.0.1", 0), handler)
    if not STARTTLS:
        service.socket = TLS.wrap_socket(service.socket, server_side=True)
    threading.Thread(target=service.serve_forever, daemon=True).start()
    return f"localhost:{service.server_address[1]}"


mail = {"EmailAddress": GLib.Variant("s", IDENTITY), "Name": GLib.Variant("s", "Casey Lee"),
        "SmtpUseAuth": GLib.Variant("b", True)}
for kind, handler in (("Imap", IMAP), ("Smtp", SMTPServer)):
    mail[kind+"Supported"] = GLib.Variant("b", True)
    mail[kind+"UseSsl"] = GLib.Variant("b", not STARTTLS)
    mail[kind+"UseTls"] = GLib.Variant("b", STARTTLS)
    mail[kind+"UserName"] = GLib.Variant("s", IDENTITY)
    mail[kind+"Host"] = GLib.Variant("s", server(handler))


def call(bus, sender, path, interface, method, params, invocation):
    if method == "GetAccessToken":
        assert OAUTH
        invocation.return_value(GLib.Variant("(si)", ("example-token", 3600)))
    elif method == "GetPassword":
        assert not OAUTH
        purpose, = params.unpack()
        assert purpose in ("imap-password", "smtp-password")
        invocation.return_value(GLib.Variant("(s)", (purpose.replace("password", "test"),)))
    else:
        if Path("offline").exists():
            Path("offline-error").touch()
            invocation.return_dbus_error("org.gnome.OnlineAccounts.Error.Failed", "Offline")
            return
        auth = ".OAuth2Based" if OAUTH else ".PasswordBased"
        objects = {} if Path("empty").exists() else {PATH: {GOA + ".Mail": mail, GOA + auth: {}}}
        if Path("two").exists():
            other = dict(mail, EmailAddress=GLib.Variant("s", "ada@example.test"))
            objects[PATH + "_other"] = {GOA + ".Mail": other, GOA + auth: {}}
        invocation.return_value(GLib.Variant("(a{oa{sa{sv}}})", (objects,)))


connection = Gio.bus_get_sync(Gio.BusType.SESSION)
for path, spec in [
    (ROOT, '<interface name="org.freedesktop.DBus.ObjectManager"><method name="GetManagedObjects">'
           '<arg type="a{oa{sa{sv}}}" direction="out"/></method></interface>'),
    (PATH, '<interface name="org.gnome.OnlineAccounts.PasswordBased"><method name="GetPassword">'
           '<arg type="s" direction="in"/><arg type="s" direction="out"/></method></interface>'),
    (PATH, '<interface name="org.gnome.OnlineAccounts.OAuth2Based"><method name="GetAccessToken">'
           '<arg type="s" direction="out"/><arg type="i" direction="out"/></method></interface>'),
]:
    info = Gio.DBusNodeInfo.new_for_xml("<node>" + spec + "</node>")
    connection.register_object(path, info.interfaces[0], call, None, None)
Gio.bus_own_name_on_connection(connection, GOA, Gio.BusNameOwnerFlags.NONE,
                               lambda *_: Path("ready").touch(), None)
GLib.MainLoop().run()
