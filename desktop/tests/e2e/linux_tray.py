"""Private StatusNotifier watcher and native X11 close request for an Xvfb test."""
from contextlib import contextmanager
import ctypes as c
import os
from pathlib import Path
import re
import subprocess
from tempfile import TemporaryDirectory

from app import process


@contextmanager
def tray_watcher():
    from gi.repository import Gio, GLib

    service = 'org.kde.StatusNotifierWatcher'
    path = '/StatusNotifierWatcher'
    with TemporaryDirectory(prefix='social-e2e-tray-') as directory:
        config = Path(directory, 'bus.conf')
        # No service activation dirs: do not start the host's desktop portals or keyring.
        config.write_text(f'''<busconfig>
          <type>session</type><listen>unix:tmpdir={directory}</listen><auth>EXTERNAL</auth>
          <policy context="default">
            <allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/>
          </policy>
        </busconfig>''')
        with process(['dbus-daemon', f'--config-file={config}', '--nofork', '--print-address=1'],
                     stdout=subprocess.PIPE, text=True) as bus:
            yield from _registered_tray(bus.stdout.readline().strip(), service, path, Gio, GLib)


def _registered_tray(address, service, path, Gio, GLib):
    flags = Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION
    connection = Gio.DBusConnection.new_for_address_sync(address, flags, None, None)
    interface = Gio.DBusNodeInfo.new_for_xml(f'''
        <node><interface name="{service}">
          <method name="RegisterStatusNotifierItem"><arg type="s" direction="in"/></method>
        </interface></node>
    ''').interfaces[0]
    registered = []

    def register(_connection, _sender, _object_path, _interface, _method, args, invocation):
        registered.append(args.unpack()[0])
        invocation.return_value(None)

    connection.register_object(path, interface, register)
    connection.call_sync('org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
                         'RequestName', GLib.Variant('(su)', (service, 0)), None,
                         Gio.DBusCallFlags.NONE, 1000, None)

    def ready():
        context = GLib.MainContext.default()
        while context.pending():
            context.iteration(False)
        return bool(registered)

    def activate():
        connection.call_sync(registered[-1], '/StatusNotifierItem', 'org.kde.StatusNotifierItem',
                             'Activate', GLib.Variant('(ii)', (0, 0)), None,
                             Gio.DBusCallFlags.NONE, 3000, None)

    try:
        yield address, ready, activate
    finally:
        connection.close_sync(None)


def _xwininfo(*args):
    return subprocess.check_output(['xwininfo', *args], text=True, timeout=3,
                                   env=dict(os.environ, LC_ALL='C.UTF-8'))


def main_window_id():
    info = _xwininfo('-root', '-tree')
    windows = re.findall(r'^\s*(0x[0-9a-f]+) "[^"\n]*\[DEV [^"\n]* E2E\]"', info, re.M)
    assert len(windows) == 1, f'expected one E2E window:\n{info}'
    return windows[0]


def is_hidden(window):
    return 'Map State: IsUnMapped' in _xwininfo('-id', window)


def request_close(window):
    # No window manager under Xvfb; send the ICCCM message a window manager sends for Close.
    class ClientMessage(c.Structure):
        _fields_ = [('type', c.c_int), ('serial', c.c_ulong), ('send_event', c.c_int),
                    ('display', c.c_void_p), ('window', c.c_ulong), ('message_type', c.c_ulong),
                    ('format', c.c_int), ('data', c.c_long * 5)]

    class Event(c.Union):
        _fields_ = [('client', ClientMessage), ('padding', c.c_long * 24)]

    x11 = c.CDLL('libX11.so.6')
    x11.XOpenDisplay.argtypes = [c.c_char_p]
    x11.XOpenDisplay.restype = c.c_void_p
    x11.XInternAtom.argtypes = [c.c_void_p, c.c_char_p, c.c_int]
    x11.XInternAtom.restype = c.c_ulong
    x11.XSendEvent.argtypes = [c.c_void_p, c.c_ulong, c.c_int, c.c_long, c.POINTER(Event)]
    x11.XCloseDisplay.argtypes = [c.c_void_p]
    display = x11.XOpenDisplay(None)
    assert display, 'XOpenDisplay failed'
    try:
        target = int(window, 16)
        event = Event(client=ClientMessage(type=33, display=display, window=target, format=32))
        event.client.message_type = x11.XInternAtom(display, b'WM_PROTOCOLS', False)
        event.client.data[0] = x11.XInternAtom(display, b'WM_DELETE_WINDOW', False)
        assert x11.XSendEvent(display, target, False, 0, c.byref(event))
    finally:
        x11.XCloseDisplay(display)
