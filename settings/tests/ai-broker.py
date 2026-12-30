#!/usr/bin/python3
"""Stands in for org.a5os.Actions on the private bus of ai.sh."""
import os
from pathlib import Path

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

assert os.environ["XDG_RUNTIME_DIR"] == os.environ["HOME"] + "/runtime"
DBusGMainLoop(set_as_default=True)
NAME = "org.a5os.Actions"
home = Path(os.environ["HOME"])
bus = dbus.SessionBus()
name = dbus.service.BusName(NAME, bus, do_not_queue=True)
method = dbus.service.method
TIME = 1797080400  # 12 December 2026


class Broker(dbus.service.Object):
    grants = [("g1", "label:claude", "files.names", TIME), ("g2", "label:claude", "windows", TIME),
              ("g3", "workspace:ui-tests", "settings.open", TIME), ("g4", "label:other", "new.scope", TIME)]

    changes = [("c1", "label:claude", "Dock moved from Left to Right", TIME, ""),
               ("c2", "person", "Style changed from Dark to Light", TIME, "The setting has changed since."),
               ("c3", "label:claude", "Window gaps turned off", TIME, "")]

    def check(self):
        if (home / "broker-fails").exists():
            raise dbus.exceptions.DBusException("Private detail", name=NAME + ".Error.Unavailable")

    def record(self, *words):
        with (home / "broker-log").open("a") as log:
            print(*words, file=log)

    @method(NAME, out_signature="a(sssx)")
    def ListGrants(self):
        self.check()
        return dbus.Array(self.grants, signature="(sssx)")

    @method(NAME, in_signature="s")
    def Revoke(self, grant):
        self.check()
        self.record("Revoke", grant)
        Broker.grants = [g for g in self.grants if g[0] != grant]
        self.GrantsChanged()

    @method(NAME, in_signature="s")
    def RevokeAll(self, client):
        self.check()
        self.record("RevokeAll", client)
        Broker.grants = [g for g in self.grants if client and g[1] != client]
        self.GrantsChanged()

    @method(NAME, out_signature="a(sssxs)")
    def ListChanges(self):
        self.check()
        if (home / "old-broker").exists():
            raise dbus.exceptions.DBusException("", name="org.freedesktop.DBus.Error.UnknownMethod")
        return dbus.Array(self.changes, signature="(sssxs)")

    @method(NAME, in_signature="s")
    def Undo(self, change):
        self.record("Undo", change)
        if change == "c3":
            # Changed by the person after Settings had listed it.
            Broker.changes = [(*c[:4], "The setting has changed since.") for c in self.changes]
            raise dbus.exceptions.DBusException("The setting has changed since.", name=NAME + ".Error.NotFound")
        Broker.changes = [c for c in self.changes if c[0] != change]
        self.ChangesChanged()

    @dbus.service.signal(NAME)
    def GrantsChanged(self):
        pass

    @dbus.service.signal(NAME)
    def ChangesChanged(self):
        pass


broker = Broker(bus, "/org/a5os/Actions")
(home / "broker-ready").touch()
GLib.MainLoop().run()
