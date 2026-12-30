#!/usr/bin/python3
"""NetworkManager fixture for wifi.sh. Record only non-sensitive events."""
import os

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

assert os.environ["DBUS_SYSTEM_BUS_ADDRESS"] == os.environ["DBUS_SESSION_BUS_ADDRESS"]
assert os.environ["GSETTINGS_BACKEND"] == "memory"
DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
nm = "org.freedesktop.NetworkManager"
root = "/org/freedesktop/NetworkManager"
active = nm + ".Connection.Active"
profile = nm + ".Settings.Connection"
ap = nm + ".AccessPoint"
device = nm + ".Device"
wireless = device + ".Wireless"
properties = "org.freedesktop.DBus.Properties"
name = dbus.service.BusName(nm, bus, do_not_queue=True)
method = dbus.service.method
path = dbus.ObjectPath
uint = dbus.UInt32
points = {
    "/studio": ("Studio", 94, 0x100),
    "/guest": ("Guest", 76, 0),
    "/campus": ("Campus", 69, 0x200),
    "/loft": ("Loft", 55, 0x400),
}
after_scan = {
    "/hall": ("The west wing conference room", 88, 0x500),
    "/cafe": ("Coffee & Tea <Free>", 75, 0),
    "/library": ("Library", 46, 0x800),
    "/courtyard": ("Courtyard", 38, 0x100),
    "/garden": ("Garden", 17, 0x400),
}


def access_point(obj):
    title, strength, flags = points[obj]
    return {"Ssid": dbus.ByteArray(title.encode()), "Strength": dbus.Byte(strength),
            "Flags": uint(bool(flags)), "RsnFlags": uint(flags), "WpaFlags": uint(0)}


class Network(dbus.service.Object):
    attempts = 0
    state = 1
    current = "/"
    last_scan = 1

    @method("org.freedesktop.DBus.ObjectManager", out_signature="a{oa{sa{sv}}}")
    def GetManagedObjects(self):
        objects = {root: {nm: {"WirelessEnabled": True, "WirelessHardwareEnabled": True}},
                   "/radio": {device: {"Managed": True, "Interface": "wlan0",
                                      "State": uint(100 if Network.current != "/" else 30),
                                      "AvailableConnections": [path("/saved")]},
                              wireless: {"ActiveAccessPoint": path(Network.current),
                                         "LastScan": dbus.Int64(Network.last_scan),
                                         "AccessPoints": list(map(path, points))}}}
        objects.update({obj: {ap: access_point(obj)} for obj in points})
        return objects

    @dbus.service.signal(properties, signature="sa{sv}as")
    def PropertiesChanged(self, interface, changed, invalidated):
        pass

    @method(wireless, in_signature="a{sv}")
    def RequestScan(self, options):
        assert self.__dbus_object_path__ == "/radio" and not options
        GLib.timeout_add(200, self.scanned)

    def scanned(self):
        points.update(after_scan)
        Network.last_scan += 1
        self.PropertiesChanged(wireless, {"LastScan": dbus.Int64(Network.last_scan)}, [])
        print("scanned", flush=True)
        return False

    @method(device)
    def Disconnect(self):
        assert self.__dbus_object_path__ == "/radio" and Network.current != "/"
        Network.current = "/"
        print("disconnected", flush=True)

    @method(properties, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        assert interface == ap
        return access_point(self.__dbus_object_path__)

    @method(profile, out_signature="a{sa{sv}}")
    def GetSettings(self):
        assert self.__dbus_object_path__ == "/saved"
        return {"802-11-wireless": {"ssid": dbus.ByteArray(b"Campus")},
                "802-11-wireless-security": {"key-mgmt": "wpa-eap"}}

    @method(nm, in_signature="ooo", out_signature="o")
    def ActivateConnection(self, saved, radio, point):
        assert saved == "/saved" and radio == "/radio" and point == "/campus"
        Network.state = 2
        Network.current = point
        print("saved", flush=True)
        return "/active"

    @method(nm, in_signature="a{sa{sv}}ooa{sv}", out_signature="ooa{sv}")
    def AddAndActivateConnection2(self, settings, radio, point, options):
        assert options["persist"] == "volatile" and radio == "/radio"
        assert settings["connection"]["permissions"][0].startswith("user:")
        assert bytes(settings["802-11-wireless"]["ssid"]) == points[point][0].encode()
        security = settings.get("802-11-wireless-security")
        Network.state = 1
        if point == "/studio":
            assert security["key-mgmt"] == "wpa-psk" and security["psk"]
            Network.attempts += 1
            GLib.timeout_add(200, active_object.complete, Network.attempts > 1)
        elif point == "/guest":
            assert not security
        else:
            assert point == "/loft" and security["key-mgmt"] == "sae"
            raise dbus.exceptions.DBusException("private backend detail", name=nm + ".PermissionDenied")
        print(point, flush=True)
        return "/new", "/active", {}

    @method(properties, in_signature="ss", out_signature="v")
    def Get(self, interface, key):
        assert interface == active and key == "State"
        return uint(Network.state)

    @dbus.service.signal(active, signature="uu")
    def StateChanged(self, state, reason):
        pass

    def complete(self, success):
        Network.state = 2 if success else 4
        Network.current = "/studio" if success else "/"
        self.StateChanged(Network.state, 0 if success else 10)
        return False

    @method(nm, in_signature="o")
    def DeactivateConnection(self, obj):
        assert obj == "/active"
        print("canceled", flush=True)

    @method(profile)
    def Save(self):
        assert self.__dbus_object_path__ == "/new" and Network.state == 2
        print("persisted", flush=True)


active_object = Network(bus, "/active")
objects = [Network(bus, obj) for obj in [root, "/org/freedesktop", "/saved", "/new",
                                         "/radio", *points, *after_scan]]
print("ready", flush=True)
GLib.MainLoop().run()
