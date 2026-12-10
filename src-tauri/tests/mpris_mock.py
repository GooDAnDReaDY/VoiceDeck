#!/usr/bin/env python3
"""Minimal MPRIS player used by the ignored Rust integration test.

Usage: mpris_mock.py <state-file> <ready-file>
"""
import sys

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
state_path, ready_path = sys.argv[1], sys.argv[2]
state = {"status": "Playing"}


def write_state():
    with open(state_path, "w", encoding="utf-8") as fh:
        fh.write(state["status"])


class Player(dbus.service.Object):
    @dbus.service.method("org.mpris.MediaPlayer2.Player", in_signature="", out_signature="")
    def Play(self):
        state["status"] = "Playing"
        write_state()

    @dbus.service.method("org.mpris.MediaPlayer2.Player", in_signature="", out_signature="")
    def Pause(self):
        state["status"] = "Paused"
        write_state()

    @dbus.service.method(
        "org.freedesktop.DBus.Properties", in_signature="ss", out_signature="v"
    )
    def Get(self, interface, prop):
        if prop == "PlaybackStatus":
            return dbus.String(state["status"], variant_level=1)
        return dbus.String("", variant_level=1)

    @dbus.service.method(
        "org.freedesktop.DBus.Properties", in_signature="s", out_signature="a{sv}"
    )
    def GetAll(self, interface):
        return {"PlaybackStatus": dbus.String(state["status"], variant_level=1)}


bus = dbus.SessionBus()
name = dbus.service.BusName("org.mpris.MediaPlayer2.MockPlayer", bus)
player = Player(bus, "/org/mpris/MediaPlayer2")
write_state()
with open(ready_path, "w", encoding="utf-8") as fh:
    fh.write("ready")
GLib.MainLoop().run()
