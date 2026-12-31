"""Run with the triton-engine libtest executable, PyGObject and dbus-run-session."""

import os
import subprocess
import sys

from gi.repository import Gio, GLib

# Run the fixture and test binary under a fresh bus, never the login session.
if len(sys.argv) == 2:
    import tempfile

    with tempfile.NamedTemporaryFile(mode="w") as config:
        config.write(
            '<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>'
        )
        config.flush()
        sys.exit(
            subprocess.run(
                [
                    "dbus-run-session",
                    "--config-file=" + config.name,
                    "--",
                    sys.executable,
                    __file__,
                    sys.argv[1],
                    "private",
                ],
                timeout=20,
                check=False,
            ).returncode
        )
assert len(sys.argv) == 3 and sys.argv[2] == "private"
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
path = "/org/freedesktop/portal/desktop"
loop = GLib.MainLoop()


def call(c, sender, p, i, name, params, inv):
    print(name, params, flush=True)
    if name == "Inhibit":
        assert params[1] == 4
        if params[2]["reason"] == "Expired":
            return inv.return_value(GLib.Variant("(o)", ("/expired",)))
        return inv.return_value(GLib.Variant("(o)", ("/guard",)))
    if name == "RequestBackground":
        opts = params[1]
        req = (
            path
            + "/request/"
            + sender[1:].replace(".", "_")
            + "/"
            + opts["handle_token"]
        )
        inv.return_value(GLib.Variant("(o)", (req,)))
        bus.emit_signal(
            sender,
            req,
            "org.freedesktop.portal.Request",
            "Response",
            GLib.Variant(
                "(ua{sv})",
                (0, {"background": GLib.Variant("b", opts["reason"] == "allow")}),
            ),
        )
        return
    if name == "AddNotification":
        assert params[1]["body"] == "40%"
        assert params[1]["buttons"][0]["action"] == "app.show"
        bus.call(
            sender,
            "/org/example/TritonTest",
            "org.freedesktop.Application",
            "ActivateAction",
            GLib.Variant(
                "(sava{sv})",
                ("show", [], {"activation-token": GLib.Variant("s", "test-token")}),
            ),
            None,
            0,
            3000,
            None,
            None,
        )
    inv.return_value(None)


nodes = []
for iface, methods in [
    (
        "Notification",
        [("AddNotification", ["s", "a{sv}"]), ("RemoveNotification", ["s"])],
    ),
    ("Inhibit", [("Inhibit", ["s", "u", "a{sv}"])]),
    ("Background", [("RequestBackground", ["s", "a{sv}"])]),
    ("Request", [("Close", [])]),
]:
    xml = f'<node><interface name="org.freedesktop.portal.{iface}">'
    for name, args in methods:
        xml += f'<method name="{name}">' + "".join(
            f'<arg type="{a}" direction="in"/>' for a in args
        )
        if iface in ("Inhibit", "Background"):
            xml += '<arg type="o" direction="out"/>'
        xml += "</method>"
    node = Gio.DBusNodeInfo.new_for_xml(xml + "</interface></node>")
    nodes.append(node)
    bus.register_object(
        "/guard" if iface == "Request" else path, node.interfaces[0], call, None, None
    )


def ready(*args):
    global proc
    proc = subprocess.Popen(
        [sys.argv[1], "private_services_roundtrip", "--ignored", "--nocapture"],
        env=dict(os.environ, TRITON_TEST_BUS="private"),
    )
    GLib.child_watch_add(proc.pid, done)


def done(pid, status):
    global code
    code = os.waitstatus_to_exitcode(status)
    loop.quit()


Gio.bus_own_name_on_connection(bus, "org.freedesktop.portal.Desktop", 0, ready, None)
loop.run()
sys.exit(code)
