#!/usr/bin/python3 -I
"""Stand in for systemd-localed on a private bus. Only properties, no setters."""
import os
import sys

from gi.repository import Gio, GLib

XML = '''<node><interface name="org.freedesktop.locale1">
<property name="X11Layout" type="s" access="read"/>
<property name="X11Variant" type="s" access="read"/>
</interface></node>'''
assert os.environ['DBUS_SYSTEM_BUS_ADDRESS'] == os.environ['DBUS_SESSION_BUS_ADDRESS']
values = {'X11Layout': sys.argv[1], 'X11Variant': sys.argv[2]}


def read(_bus, _sender, _path, _interface, name):
    return GLib.Variant('s', values[name])


def acquired(bus, _name):
    bus.register_object('/org/freedesktop/locale1',
                        Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0], None, read, None)


Gio.bus_own_name(Gio.BusType.SESSION, 'org.freedesktop.locale1', Gio.BusNameOwnerFlags.NONE,
                 acquired, lambda *_: print('ready', flush=True), lambda *_: sys.exit(1))
GLib.MainLoop().run()
