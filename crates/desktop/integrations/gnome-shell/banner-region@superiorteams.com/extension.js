import Gio from 'gi://Gio';
import GLib from 'gi://GLib';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const BUS_NAME = 'com.superiorteams.BannerRegion1';
const OBJECT_PATH = '/com/superiorteams/BannerRegion1';
const INTERFACE = `<node><interface name="${BUS_NAME}">
  <method name="GetState">
    <arg type="b" direction="out" name="occupied"/>
    <arg type="b" direction="out" name="fullscreen"/>
    <arg type="i" direction="out" name="x"/><arg type="i" direction="out" name="y"/>
    <arg type="i" direction="out" name="width"/><arg type="i" direction="out" name="height"/>
  </method>
  <signal name="Changed">
    <arg type="b" name="occupied"/><arg type="b" name="fullscreen"/>
    <arg type="i" name="x"/><arg type="i" name="y"/>
    <arg type="i" name="width"/><arg type="i" name="height"/>
  </signal>
</interface></node>`;

export default class BannerRegion extends Extension {
    enable() {
        this.tray = Main.messageTray;
        this.container = this.tray?._bannerBin;
        if (!this.container || !('_banner' in this.tray))
            return;

        this.connections = [];
        this.connect(this.tray, 'notify::visible');
        this.connect(this.tray, 'queue-changed');
        this.connect(this.container, 'notify::mapped');
        this.connect(this.container, 'notify::allocation');
        this.connect(this.container, 'notify::translation-x');
        this.connect(this.container, 'notify::translation-y');
        this.connect(Main.layoutManager, 'monitors-changed');
        this.connect(global.display, 'in-fullscreen-changed');

        this.exported = Gio.DBusExportedObject.wrapJSObject(INTERFACE, this);
        this.exported.export(Gio.DBus.session, OBJECT_PATH);
        this.owner = Gio.bus_own_name_on_connection(
            Gio.DBus.session, BUS_NAME, Gio.BusNameOwnerFlags.NONE, null, null);
    }

    connect(object, signal) {
        this.connections.push([object, object.connect(signal, () => this.scheduleChanged())]);
    }

    GetState() {
        const monitor = Main.layoutManager.primaryMonitor;
        if (!monitor)
            return [false, true, 0, 0, 1, 1];

        // Keep the reservation through fade-out. The Shell removes the banner
        // actor once the exit animation completes.
        const occupied = !!this.tray._banner && this.tray.visible;
        const [x, y] = occupied ? this.container.get_transformed_position() : [monitor.x, monitor.y];
        const [w, h] = occupied ? this.container.get_transformed_size() : [monitor.width, monitor.height];
        return [occupied, monitor.inFullscreen, Math.floor(x), Math.floor(y),
            Math.max(1, Math.ceil(w)), Math.max(1, Math.ceil(h))];
    }

    scheduleChanged() {
        if (this.idle)
            return;
        this.idle = GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
            this.idle = 0;
            const state = this.GetState();
            const encoded = state.join(',');
            if (encoded !== this.lastState) {
                this.lastState = encoded;
                this.exported?.emit_signal('Changed', new GLib.Variant('(bbiiii)', state));
            }
            return GLib.SOURCE_REMOVE;
        });
    }

    disable() {
        if (this.idle)
            GLib.Source.remove(this.idle);
        for (const [object, id] of this.connections ?? [])
            object.disconnect(id);
        if (this.owner)
            Gio.bus_unown_name(this.owner);
        this.exported?.unexport();
        this.idle = 0;
        this.owner = 0;
        this.connections = [];
        this.exported = null;
        this.tray = null;
        this.container = null;
        this.lastState = null;
    }
}
