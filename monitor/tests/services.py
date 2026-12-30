"""Private systemd manager fixture. The test only addresses the temporary bus."""
import os
from gi.repository import Gio, GLib

assert os.environ["DBUS_SESSION_BUS_ADDRESS"] == os.environ["DBUS_SYSTEM_BUS_ADDRESS"]
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
manager = Gio.DBusNodeInfo.new_for_xml("""
<node>
  <interface name="org.freedesktop.systemd1.Manager">
    <method name="ListUnitsByPatterns">
      <arg type="as" direction="in"/><arg type="as" direction="in"/>
      <arg type="a(ssssssouso)" direction="out"/>
    </method>
    <method name="StopUnit">
      <arg type="s" direction="in"/><arg type="s" direction="in"/>
      <arg type="o" direction="out"/>
    </method>
  </interface>
</node>
""")
running = True


def handle(_bus, _sender, _path, _interface, method, params, invocation):
    global running
    if method == "ListUnitsByPatterns":
        assert params.unpack()[1] in (["*.service"], ["app-*@autostart.service"])
        status = ("active", "running") if running else ("inactive", "dead")
        unit = ("example.service", "Example service", "loaded", *status, "", "/example", 0, "", "/")
        invocation.return_value(GLib.Variant("(a(ssssssouso))", ([unit],)))
    elif method == "StopUnit":
        assert params.unpack() == ("example.service", "fail")
        running = False
        print("stopped", flush=True)
        invocation.return_value(GLib.Variant("(o)", ("/job/1",)))


properties = Gio.DBusNodeInfo.new_for_xml("""
<node>
  <interface name="org.freedesktop.DBus.Properties">
    <method name="GetAll">
      <arg type="s" direction="in"/><arg type="a{sv}" direction="out"/>
    </method>
  </interface>
</node>
""")


def details(_bus, _sender, _path, _interface, _method, params, invocation):
    if params.unpack()[0].endswith(".Unit"):
        data = {
            "SourcePath": GLib.Variant("s", os.environ["XDG_CONFIG_DIRS"] + "/autostart/example.desktop"),
            "ActiveEnterTimestampMonotonic": GLib.Variant("t", 540000),
            "InactiveExitTimestampMonotonic": GLib.Variant("t", 420000),
            "ActiveState": GLib.Variant("s", "active"),
            "Requires": GLib.Variant("as", ["example.socket"]),
            "After": GLib.Variant("as", ["basic.target", "example.socket"]),
        }
    else:
        data = {"Result": GLib.Variant("s", "success")}
        print("details", flush=True)
    invocation.return_value(GLib.Variant("(a{sv})", (data,)))


bus.register_object("/example", properties.interfaces[0], details)
bus.register_object("/org/freedesktop/systemd1", manager.interfaces[0], handle)
Gio.bus_own_name_on_connection(bus, "org.freedesktop.systemd1", Gio.BusNameOwnerFlags.NONE)
GLib.MainLoop().run()
