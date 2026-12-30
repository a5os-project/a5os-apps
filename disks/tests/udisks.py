"""Simulated media on the test session bus only."""
import os
import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

assert os.environ["DBUS_SYSTEM_BUS_ADDRESS"] == os.environ["DBUS_SESSION_BUS_ADDRESS"]
assert os.environ["GSETTINGS_BACKEND"] == "memory"
DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
name = "org.freedesktop.UDisks2"
root = "/org/freedesktop/UDisks2"
manager = "org.freedesktop.DBus.ObjectManager"
fs = name + ".Filesystem"
drive = name + ".Drive"
block = name + ".Block"
u64 = dbus.UInt64
path = dbus.ObjectPath
service = dbus.service.BusName(name, bus, do_not_queue=True)
objects = {}
gb = 10**9


def blob(text):
    return dbus.ByteArray(text.encode() + b"\0")


def mounts(location):
    return dbus.Array([blob(location)] if location else [], signature="ay")


def disk(device, model, size, parts, removable=True):
    key = path(root + "/drives/" + device)
    table = path(root + "/block_devices/" + device)
    objects[key] = {drive: dict(Model=model, Removable=removable, Ejectable=removable,
                                ConnectionBus="usb" if removable else "",
                                TimeDetected=u64(100), TimeMediaDetected=u64(100))}
    props = dict(Drive=key, Device=blob("/dev/" + device), Size=u64(size * gb),
                 HintSystem=not removable, HintIgnore=False)
    objects[table] = {block: props, name + ".PartitionTable": {"Type": "gpt"}}
    offset = 0
    for i, (label, kind, amount, location) in enumerate(parts, 1):
        suffix = ("p" if device[-1].isdigit() else "") + str(i)
        part = path(table + suffix)
        objects[part] = {
            block: dict(props, Device=blob("/dev/" + device + suffix),
                        Size=u64(amount * gb), IdLabel=label, IdType=kind,
                        IdUUID="uuid-" + device + suffix, IdUsage="filesystem"),
            name + ".Partition": dict(Table=table, Offset=u64(offset * gb), Number=dbus.UInt32(i)),
            fs: {"MountPoints": mounts(location)}}
        offset += amount
    return key, part


system, _ = disk("nvme0n1", "Atlas Pro", 1000, [
    ("EFI System", "vfat", 1, ""),
    ("Horizon", "ext4", 640, "/"),
    ("Projects", "ext4", 359, "/mnt/projects")], False)
objects[system][name + ".NVMe.Controller"] = dict(
    SmartUpdated=u64(100), SmartTemperature=dbus.UInt16(309),
    SmartCriticalWarning=dbus.Array([], signature="s"))
usb, volume = disk("sda", "Pocket SSD", 500, [("Studio", "exfat", 500, "")])
disk("sdb", "Camera Card", 64, [("DCIM", "vfat", 64, "")])


class Manager(dbus.service.Object):
    mode = "normal"

    @dbus.service.signal(manager, signature="oas")
    def InterfacesRemoved(self, obj, interfaces):
        pass

    @dbus.service.method("org.a5os.Test", in_signature="s")
    def Change(self, mode):
        if mode == "progress":
            for i in range(50):
                job.PropertiesChanged(name + ".Job", {"Progress": i / 50}, [])
            self.InterfacesRemoved(job_path, [name + ".Job"])
            return
        if mode == "other":
            objects[volume][block]["IdLabel"] = "Edited"
        if mode == "normal" and self.mode == "other":
            objects[volume][block]["IdLabel"] = "Studio"
        self.mode = mode
        for _ in range(3):
            self.InterfacesRemoved(system, [drive])


    @dbus.service.method(manager, out_signature="a{oa{sa{sv}}}")
    def GetManagedObjects(self):
        print("Read", flush=True)
        if self.mode == "error":
            raise dbus.exceptions.DBusException("Service unavailable", name=name + ".Error.Failed")
        if self.mode == "empty":
            return {}
        return objects


class Job(dbus.service.Object):
    @dbus.service.signal("org.freedesktop.DBus.Properties", signature="sa{sv}as")
    def PropertiesChanged(self, interface, changed, invalidated):
        pass


job_path = path(root + "/jobs/1")
job = Job(bus, job_path)


class Volume(dbus.service.Object):
    @dbus.service.method(fs, in_signature="a{sv}", out_signature="s")
    def Mount(self, options):
        assert not options
        print("Mount", flush=True)
        objects[volume][fs]["MountPoints"] = mounts("/media/studio")
        return "/media/studio"

    @dbus.service.method(fs, in_signature="a{sv}")
    def Unmount(self, options):
        assert not options
        if instances[0].mode == "busy":
            print("Busy", flush=True)
            raise dbus.exceptions.DBusException("Volume is busy", name=name + ".Error.DeviceBusy")
        print("Unmount", flush=True)
        objects[volume][fs]["MountPoints"] = mounts("")


class Disk(dbus.service.Object):
    @dbus.service.method(drive, in_signature="a{sv}")
    def Eject(self, options):
        assert not options and not objects[volume][fs]["MountPoints"]
        print("Eject", flush=True)
        del objects[usb]


instances = [Manager(bus, root), Volume(bus, volume), Disk(bus, usb)]
print("Ready", flush=True)
GLib.MainLoop().run()
