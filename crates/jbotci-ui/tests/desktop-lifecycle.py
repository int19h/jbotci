"""Run the retained-document bridge tests in a GTK WebKit webview."""

import json
from pathlib import Path

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import GLib, Gtk, WebKit2


tests = Path(__file__).resolve().parent
sources = {
    path.stem: path.read_text()
    for path in (tests.parent / "src" / "desktop").glob("*.js")
}
status = 1


def finished(_manager, result):
    global status
    output = json.loads(result.get_js_value().to_string())
    print(json.dumps(output, sort_keys=True))
    status = 0 if output.get("passed") else 1
    Gtk.main_quit()


def timed_out():
    print("Desktop bridge test timed out")
    Gtk.main_quit()
    return False


manager = WebKit2.UserContentManager()
manager.register_script_message_handler("result")
manager.connect("script-message-received::result", finished)
view = WebKit2.WebView.new_with_user_content_manager(manager)
window = Gtk.Window()
window.add(view)
window.show_all()
script = f"const sources = {json.dumps(sources)};\n" + (tests / "desktop-lifecycle.js").read_text()
view.load_html(
    '<!doctype html><html><body><div id="host"></div>'
    f"<script>{script}</script></body></html>",
    "https://jbotci.test/",
)
GLib.timeout_add_seconds(30, timed_out)
Gtk.main()
window.destroy()
raise SystemExit(status)
