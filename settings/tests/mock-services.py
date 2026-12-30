#!/usr/bin/python3
"""Private-bus fixtures for services.sh and isolated display captures."""
import os
import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

assert os.environ["DBUS_SYSTEM_BUS_ADDRESS"] == os.environ["DBUS_SESSION_BUS_ADDRESS"]
assert os.environ["GSETTINGS_BACKEND"] == "memory"
DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
names = []
objects = []
method = dbus.service.method
path = dbus.ObjectPath
uint = dbus.UInt32
display = "org.gnome.Mutter.DisplayConfig"
nm = "org.freedesktop.NetworkManager"
color = "org.freedesktop.ColorManager"
accounts = "org.freedesktop.Accounts"
bluez = "org.bluez"
for name in [display, nm, color, accounts, bluez]:
    names.append(dbus.service.BusName(name, bus, do_not_queue=True))


def record(*args):
    print(*args, flush=True)


class Displays(dbus.service.Object):
    @method(display, out_signature="ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv}")
    def GetCurrentState(self):
        monitors = []
        layout = []
        for i, (connector, name, width, height, scale) in enumerate([
            ("eDP-1", "Built-in Display", 2880, 1800, 1.5),
            ("DP-1", "Studio Display", 2560, 1440, 1.0),
        ]):
            spec = (connector, "A5", name, "")
            modes = [("native", width, height, 60., scale, [1., 1.25, 1.5, 2.], {"is-current": True}),
                     ("hd", 1920, 1080, 60., 1., [1., 2.], {})]
            monitors.append((spec, modes, {"display-name": name}))
            layout.append((i * 1920, 0, scale, 0, not i, [spec], {}))
        return 17, monitors, layout, {"layout-mode": uint(1)}

    @dbus.service.signal(display, signature="")
    def MonitorsChanged(self):
        record("MonitorsChanged")

    @method(display, in_signature="uua(iiduba(ssa{sv}))a{sv}")
    def ApplyMonitorsConfig(self, serial, method, layout, options):
        assert serial == 17 and method == 2 and len(layout) == 2
        record("ApplyMonitorsConfig", *(f"{x},{y},{s}" for x,y,s,*_ in layout))
        # Simulate Mutter returning to the original configuration.
        GLib.timeout_add(60, self.MonitorsChanged)


class Bluetooth(dbus.service.Object):
    paired = False
    connected = False
    attempts = 0
    agent = None

    @method(bluez+".AgentManager1", in_signature="os", sender_keyword="sender")
    def RegisterAgent(self, agent, capability, sender=None):
        assert capability == "KeyboardDisplay" and Bluetooth.agent is None
        Bluetooth.agent = (sender, agent)
        record("RegisterAgent", Bluetooth.attempts + 1)

    @method(bluez+".AgentManager1", in_signature="o", sender_keyword="sender")
    def UnregisterAgent(self, agent, sender=None):
        assert Bluetooth.agent == (sender, agent)
        Bluetooth.agent = None
        record("UnregisterAgent", Bluetooth.attempts)

    @method("org.freedesktop.DBus.ObjectManager", out_signature="a{oa{sa{sv}}}")
    def GetManagedObjects(self):
        devices = {"/adapter": {bluez+".Adapter1": {"Powered": True}},
                   "/mouse": {bluez+".Device1": {"Adapter": path("/adapter"),
                              "Alias": "Travel Mouse", "Icon": "input-mouse",
                              "Paired": True, "Connected": True},
                              bluez+".Battery1": {"Percentage": dbus.Byte(84)}},
                   "/headphones": {bluez+".Device1": {"Adapter": path("/adapter"),
                                    "Alias": "Studio Headphones", "Icon": "audio-headphones",
                                    "Address": "02:00:00:9A:74:EF", "Paired": Bluetooth.paired,
                                    "Connected": Bluetooth.connected}}}
        return devices

    @method(bluez+".Adapter1")
    def StartDiscovery(self):
        record("StartDiscovery")

    @method(bluez+".Adapter1")
    def StopDiscovery(self):
        record("StopDiscovery", Bluetooth.attempts)

    @method(bluez+".Device1", async_callbacks=("success", "failure"), sender_keyword="sender")
    def Pair(self, success, failure, sender=None):
        assert self.__dbus_object_path__ == "/headphones"
        assert Bluetooth.agent[0] == sender
        Bluetooth.attempts += 1
        attempt = Bluetooth.attempts
        record("Pair", attempt)

        def ask(method_name, signature, args, done, failed=failure):
            bus.call_async(*Bluetooth.agent, bluez+".Agent1", method_name, signature,
                           [path("/headphones"), *args], done, failed)

        def finish(pin):
            assert pin == "aB07"
            Bluetooth.paired = True
            success()

        def passkey(value):
            assert value == 1234
            ask("RequestPinCode", "o", [], finish)

        def confirmed():
            record("Confirmed", attempt)
            ask("RequestPasskey", "o", [], passkey)

        def canceled(err):
            assert err.get_dbus_name() == bluez+".Error.Canceled"
            record("Prompt canceled", attempt)

        def unrelated_rejected(err):
            assert err.get_dbus_name() == bluez+".Error.Rejected"
            record("Unrelated device rejected")
            failure(dbus.exceptions.DBusException("Rejected", name=bluez+".Error.AuthenticationRejected"))

        def sender_rejected(err):
            assert err.get_dbus_name() == "org.freedesktop.DBus.Error.AccessDenied"
            record("Unrelated sender rejected")
            bus.call_async(*Bluetooth.agent, bluez+".Agent1", "RequestConfirmation", "ou",
                           [path("/mouse"), 1], success, unrelated_rejected)

        if attempt == 1:
            self.pending = failure
            ask("RequestConfirmation", "ou", [23456], confirmed, canceled)
        elif attempt == 2:
            self.pending = failure
            ask("DisplayPasskey", "ouq", [345, 0], lambda: record("Passkey displayed"))
        elif attempt == 3:
            self.other = dbus.SessionBus(private=True)
            self.other.call_async(*Bluetooth.agent, bluez+".Agent1", "RequestConfirmation", "ou",
                                  [path("/headphones"), 1], success, sender_rejected)
        else:
            ask("RequestConfirmation", "ou", [23456], confirmed)

    @method(bluez+".Device1", sender_keyword="sender")
    def CancelPairing(self, sender=None):
        assert self.pending and sender == Bluetooth.agent[0]
        record("CancelPairing", Bluetooth.attempts)
        self.pending(dbus.exceptions.DBusException("Canceled", name=bluez+".Error.AuthenticationCanceled"))
        self.pending = None

    @method(bluez+".Device1")
    def Connect(self):
        assert self.__dbus_object_path__ == "/headphones" and Bluetooth.paired
        Bluetooth.connected = True
        record("Connect headphones")

    @method(bluez+".Device1")
    def Disconnect(self):
        assert self.__dbus_object_path__ == "/headphones" and Bluetooth.connected
        Bluetooth.connected = False
        record("Disconnect headphones")


class Services(dbus.service.Object):
    active = False

    @method(accounts, in_signature="s", out_signature="o")
    def FindUserByName(self, user):
        return "/user"

    @method(accounts, out_signature="ao")
    def ListCachedUsers(self):
        return ["/user", "/guest"]

    @method(accounts+".User", in_signature="s")
    def SetRealName(self, name):
        record("SetRealName", name)

    @method(accounts+".User", in_signature="s")
    def SetLanguage(self, name):
        record("SetLanguage", name)

    @method(accounts+".User", in_signature="i")
    def SetAccountType(self, kind):
        record("SetAccountType", int(kind))

    @method(color, out_signature="ao")
    def GetDevices(self):
        return ["/monitor"]

    @method(color+".Device", in_signature="o")
    def MakeProfileDefault(self, profile):
        record("MakeProfileDefault", profile)

    @method(color+".Device", in_signature="b")
    def SetEnabled(self, enabled):
        record("SetEnabled", bool(enabled))
        raise dbus.exceptions.DBusException("Permission denied", name="org.freedesktop.DBus.Error.AccessDenied")

    @method(nm+".Settings", out_signature="ao")
    def ListConnections(self):
        return ["/profile", "/wifi"]

    @method(nm+".Settings.Connection", out_signature="a{sa{sv}}")
    def GetSettings(self):
        vpn = self.__dbus_object_path__ == "/profile"
        return {"connection": {"type": "vpn" if vpn else "802-11-wireless",
                               "id": "Office" if vpn else "Studio Wi-Fi"},
                "ipv4": {"method": "auto"}}

    @method(nm, in_signature="ooo", out_signature="o")
    def ActivateConnection(self, profile, device, ap):
        record("ActivateConnection", profile)
        Services.active = True
        return "/active"

    @method(nm, in_signature="o")
    def DeactivateConnection(self, active):
        record("DeactivateConnection", active)
        Services.active = False

    @method("org.freedesktop.DBus.Properties", in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        obj = self.__dbus_object_path__
        if interface == accounts+".User":
            return {"UserName": "alex" if obj == "/user" else "guest",
                    "RealName": "Alex" if obj == "/user" else "Guest",
                    "AccountType": dbus.Int32(int(obj == "/user")), "LocalAccount": True,
                    "SystemAccount": False, "Language": "en_US.UTF-8"}
        if interface == color+".Device":
            return {"Model": "Studio Display", "Enabled": True,
                    "Profiles": dbus.Array(["/srgb","/p3"], signature="o")}
        if interface == color+".Profile":
            return {"Title": "sRGB" if obj == "/srgb" else "Display P3"}
        if interface == nm:
            return {"ActiveConnections": dbus.Array(["/active"] if Services.active else [],signature="o")}
        if interface == nm+".Connection.Active":
            return {"Connection": path("/profile"), "State": uint(2)}
        return {}


objects.append(Displays(bus, "/org/gnome/Mutter/DisplayConfig"))
for obj in ["/", "/org/bluez", "/adapter", "/headphones"]:
    objects.append(Bluetooth(bus, obj))
for obj in ["/org/freedesktop/Accounts", "/user", "/guest", "/org/freedesktop/ColorManager",
            "/monitor", "/srgb", "/p3", "/org/freedesktop/NetworkManager",
            "/org/freedesktop/NetworkManager/Settings", "/profile", "/wifi", "/active"]:
    objects.append(Services(bus, obj))

pk = "org.freedesktop.PackageKit"
transaction = pk + ".Transaction"
names.append(dbus.service.BusName(pk, bus, do_not_queue=True))
updates = [
    (8, "libssl3t64;3.6.1-2+deb14u1;amd64;debian-forky-security", "Secure Sockets Layer toolkit — shared libraries"),
    (5, "a5os-apps;0.16.0;amd64;a5os", "A5OS desktop applications"),
    (5, "a5os-harbor;0.16.0;amd64;a5os", "Files & archive manager"),
    (9, "linux-image-amd64;7.4.2-1;amd64;debian-forky-main", "Linux for 64-bit PCs (meta-package)"),
]


class PackageKit(dbus.service.Object):
    installs = 0

    @method(pk, out_signature="o")
    def CreateTransaction(self):
        obj = f"/org/freedesktop/PackageKit/transactions/{len(objects)}"
        objects.append(PackageKit(bus, obj))
        return obj

    @method(transaction, in_signature="as")
    def SetHints(self, hints):
        assert "interactive=true" in hints

    @dbus.service.signal(transaction, signature="uss")
    def Package(self, info, package_id, summary):
        pass

    @dbus.service.signal(transaction, signature="a(uss)")
    def Packages(self, packages):
        pass

    @dbus.service.signal(transaction, signature="uu")
    def Finished(self, status, runtime):
        pass

    @dbus.service.signal(transaction, signature="us")
    def RequireRestart(self, kind, package_id):
        pass

    @dbus.service.signal(transaction, signature="us")
    def ErrorCode(self, code, details):
        pass

    @dbus.service.signal("org.freedesktop.DBus.Properties", signature="sa{sv}as")
    def PropertiesChanged(self, interface, properties, invalidated):
        pass

    @method(transaction, in_signature="b")
    def RefreshCache(self, force):
        assert force
        record("RefreshCache")
        self.Finished(1, 0)

    @method(transaction, in_signature="t")
    def GetUpdates(self, filters):
        assert not filters
        if self.installs < 3:
            self.Package(*updates[0])
            self.Packages(updates[1:])
        self.Finished(1, 0)

    @method(transaction, in_signature="tas")
    def Resolve(self, filters, packages):
        assert filters == 4 and len(packages) == len(updates)
        for name, old in zip(packages, ["3.6.1-2", "0.15.0", "0.15.0", "7.3.11-1"]):
            self.Package(1, f"{name};{old};amd64;installed", "")
        self.Finished(1, 0)

    @method(transaction, in_signature="tas")
    def UpdatePackages(self, flags, ids):
        record("UpdatePackages")
        assert flags == 2 and list(ids) == [item[1] for item in updates[:3]]
        PackageKit.installs += 1
        if self.installs == 1:
            self.PropertiesChanged(transaction, {
                "Percentage": uint(42), "AllowCancel": True, "Status": uint(8),
            }, [])
        elif self.installs == 2:
            self.ErrorCode(48, "Private backend details")
            self.Finished(2, 0)
        else:
            self.RequireRestart(4, ids[0])
            self.Finished(1, 0)

    @method(transaction)
    def Cancel(self):
        record("Cancel transaction")
        self.Finished(3, 0)


objects.append(PackageKit(bus, "/org/freedesktop/PackageKit"))
record("ready")
GLib.MainLoop().run()
