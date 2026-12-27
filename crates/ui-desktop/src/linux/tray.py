import sys

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk


def indicators():
    for name in ("AyatanaAppIndicator3", "AppIndicator3"):
        try:
            gi.require_version(name, "0.1")
            return getattr(__import__("gi.repository", fromlist=[name]), name)
        except (ValueError, ImportError, AttributeError):
            continue
    sys.exit("no app indicator library")


def entry(number, label):
    if not label:
        return Gtk.SeparatorMenuItem()
    item = Gtk.MenuItem(label=label)
    item.connect("activate", lambda _: print(number, flush=True))
    return item


library = indicators()
icon, labels = sys.argv[1], sys.argv[2:]
tray = library.Indicator.new("velacord", icon, library.IndicatorCategory.APPLICATION_STATUS)
tray.set_title("Velacord")

menu = Gtk.Menu()
for number, label in enumerate(labels):
    menu.append(entry(number, label))
menu.show_all()
tray.set_menu(menu)
tray.set_status(library.IndicatorStatus.ACTIVE)

GLib.io_add_watch(0, GLib.IO_IN | GLib.IO_HUP | GLib.IO_ERR, lambda *_: Gtk.main_quit())
Gtk.main()
