import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PanelMenu from 'resource:///org/gnome/shell/ui/panelMenu.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';

const DBUS_INTERFACE_XML = `
<node>
  <interface name="io.github.zxf.SnappyShotHelper">
    <method name="CaptureScreen">
      <arg type="s" direction="in" name="path"/>
      <arg type="b" direction="out" name="success"/>
      <arg type="s" direction="out" name="error"/>
    </method>
    <method name="CaptureArea">
      <arg type="i" direction="in" name="x"/>
      <arg type="i" direction="in" name="y"/>
      <arg type="i" direction="in" name="width"/>
      <arg type="i" direction="in" name="height"/>
      <arg type="s" direction="in" name="path"/>
      <arg type="b" direction="out" name="success"/>
      <arg type="s" direction="out" name="error"/>
    </method>
    <method name="GetCursorPosition">
      <arg type="i" direction="out" name="x"/>
      <arg type="i" direction="out" name="y"/>
    </method>
    <method name="GetMonitors">
      <arg type="s" direction="out" name="monitorsJson"/>
    </method>
    <method name="GetWindowRects">
      <arg type="s" direction="out" name="rectsJson"/>
    </method>
    <method name="PinWindow">
      <arg type="s" direction="in" name="titlePrefix"/>
      <arg type="b" direction="out" name="success"/>
    </method>
    <method name="SetWindowClickThrough">
      <arg type="s" direction="in" name="titlePrefix"/>
      <arg type="b" direction="in" name="enabled"/>
      <arg type="b" direction="out" name="success"/>
    </method>
  </interface>
</node>`;

export default class SnappyShotHelperExtension extends Extension {
    enable() {
        this._dbusImpl = Gio.DBusExportedObject.wrapJSObject(
            DBUS_INTERFACE_XML,
            this
        );
        this._dbusImpl.export(
            Gio.DBus.session,
            '/io/github/zxf/SnappyShotHelper'
        );
        this._busId = Gio.bus_own_name(
            Gio.BusType.SESSION,
            'io.github.zxf.SnappyShotHelper',
            Gio.BusNameOwnerFlags.REPLACE,
            null,
            null,
            null
        );

        this._indicator = new PanelMenu.Button(0.0, 'SnappyShot', false);
        const icon = new St.Icon({
            icon_name: 'camera-photo-symbolic',
            style_class: 'system-status-icon',
        });
        this._indicator.add_child(icon);

        const binPath = `${GLib.get_home_dir()}/.local/bin/snappy-shot`;
        const spawnShot = (extraArgs = []) => {
            try {
                GLib.spawn_async(
                    null,
                    [binPath, ...extraArgs],
                    null,
                    GLib.SpawnFlags.DEFAULT,
                    null
                );
            } catch (e) {
                logError(e, 'SnappyShot spawn failed');
            }
        };

        const addItem = (label, args = []) => {
            const item = new PopupMenu.PopupMenuItem(label);
            item.connect('activate', () => {
                this._indicator.menu.close();
                GLib.timeout_add(GLib.PRIORITY_DEFAULT, 180, () => {
                    spawnShot(args);
                    return GLib.SOURCE_REMOVE;
                });
            });
            this._indicator.menu.addMenuItem(item);
        };

        addItem('截图 (Print / Ctrl+Alt+A)', []);
        addItem('全屏截图', ['--fullscreen']);
        addItem('延时 3 秒截图', ['--delay', '3']);
        addItem('恢复上次选区', ['--repeat']);
        this._indicator.menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
        addItem('剪贴板贴图 (Ctrl+Alt+E)', ['--paste']);
        addItem('历史截图画廊', ['--gallery']);

        Main.panel.addToStatusArea('snappy-shot-indicator', this._indicator);
    }

    disable() {
        if (this._indicator) {
            this._indicator.destroy();
            this._indicator = null;
        }
        if (this._busId) {
            Gio.bus_unown_name(this._busId);
            this._busId = null;
        }
        if (this._dbusImpl) {
            this._dbusImpl.unexport();
            this._dbusImpl = null;
        }
    }

    CaptureScreenAsync(params, invocation) {
        const [path] = params;
        try {
            const file = Gio.File.new_for_path(path);
            const stream = file.replace(
                null,
                false,
                Gio.FileCreateFlags.REPLACE_DESTINATION,
                null
            );
            const screenshot = new Shell.Screenshot();
            screenshot.screenshot(false, stream, (src, res) => {
                try {
                    src.screenshot_finish(res);
                    try {
                        stream.close(null);
                    } catch (_e) {
                        // Ignore close errors after successful write
                    }
                    invocation.return_value(
                        new GLib.Variant('(bs)', [true, ''])
                    );
                } catch (err) {
                    try {
                        stream.close(null);
                    } catch (_e) {
                        // Ignore
                    }
                    invocation.return_value(
                        new GLib.Variant('(bs)', [false, String(err)])
                    );
                }
            });
        } catch (err) {
            invocation.return_value(
                new GLib.Variant('(bs)', [false, String(err)])
            );
        }
    }

    CaptureAreaAsync(params, invocation) {
        const [x, y, width, height, path] = params;
        try {
            const file = Gio.File.new_for_path(path);
            const stream = file.replace(
                null,
                false,
                Gio.FileCreateFlags.REPLACE_DESTINATION,
                null
            );
            const screenshot = new Shell.Screenshot();
            screenshot.screenshot_area(x, y, width, height, stream, (src, res) => {
                try {
                    src.screenshot_area_finish(res);
                    try {
                        stream.close(null);
                    } catch (_e) {
                        // Ignore
                    }
                    invocation.return_value(
                        new GLib.Variant('(bs)', [true, ''])
                    );
                } catch (err) {
                    try {
                        stream.close(null);
                    } catch (_e) {
                        // Ignore
                    }
                    invocation.return_value(
                        new GLib.Variant('(bs)', [false, String(err)])
                    );
                }
            });
        } catch (err) {
            invocation.return_value(
                new GLib.Variant('(bs)', [false, String(err)])
            );
        }
    }

    GetCursorPosition() {
        const [x, y] = global.get_pointer();
        return [Math.round(x), Math.round(y)];
    }

    GetMonitors() {
        const monitors = Main.layoutManager.monitors.map((m, idx) => ({
            index: idx,
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            scale: global.display.get_monitor_scale(idx) || 1.0,
            is_primary: idx === Main.layoutManager.primaryIndex,
        }));
        return JSON.stringify(monitors);
    }

    GetWindowRects() {
        const activeWorkspace = global.workspace_manager.get_active_workspace();
        const windows = global.display.get_tab_list(
            Meta.TabList.NORMAL,
            activeWorkspace
        );
        const rects = [];
        for (const win of windows) {
            if (win.minimized || !win.showing_on_its_workspace())
                continue;
            const r = win.get_frame_rect();
            if (r.width <= 0 || r.height <= 0)
                continue;
            rects.push({
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
                title: win.get_title() || '',
                wm_class: win.get_wm_class() || '',
            });
        }
        return JSON.stringify(rects);
    }

    PinWindow(titlePrefix) {
        const actors = global.get_window_actors();
        let found = false;
        for (const actor of actors) {
            const win = actor.get_meta_window();
            if (!win)
                continue;
            const title = win.get_title() || '';
            if (title.startsWith(titlePrefix)) {
                win.make_above();
                win.stick();
                found = true;
            }
        }
        return found;
    }

    SetWindowClickThrough(titlePrefix, enabled) {
        const actors = global.get_window_actors();
        let found = false;
        for (const actor of actors) {
            const win = actor.get_meta_window();
            if (!win)
                continue;
            const title = win.get_title() || '';
            if (title.startsWith(titlePrefix)) {
                actor.reactive = !enabled;
                if (enabled) {
                    win.set_opacity(180);
                } else {
                    win.set_opacity(255);
                }
                found = true;
            }
        }
        return found;
    }
}
