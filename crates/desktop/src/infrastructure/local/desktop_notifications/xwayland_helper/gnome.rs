use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::{gio, glib, prelude::*};

type Region = (bool, bool, i32, i32, i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Placement {
    Wait,
    TopCenter,
    BottomRight,
}

#[derive(Default)]
pub(super) struct Policy {
    unlocked: Cell<bool>,
    banners: Cell<bool>,
    pub(super) app_quiet: Cell<bool>,
    region: Cell<Option<Region>>,
    region_ready: Cell<bool>,
    proxies: RefCell<Vec<gio::DBusProxy>>,
    settings: RefCell<Option<gio::Settings>>,
    motion_settings: RefCell<Option<gio::Settings>>,
}

impl Policy {
    pub(super) fn animations_enabled(&self) -> bool {
        self.motion_settings
            .borrow()
            .as_ref()
            .is_none_or(|settings| settings.boolean("enable-animations"))
    }

    pub(super) fn placement(&self) -> Placement {
        if !self.unlocked.get() || !self.banners.get() || !self.region_ready.get() {
            return Placement::Wait;
        }
        match self.region.get() {
            Some((true, _, _, _, _, _)) | Some((_, true, _, _, _, _)) => Placement::Wait,
            Some(_) => Placement::TopCenter,
            // GNOME's stock banners use the top center. Keep that convention
            // when the optional occupancy provider is unavailable; only the
            // provider can tell us when it is safe to show there.
            None => Placement::TopCenter,
        }
    }

    pub(super) fn watch(self: &Rc<Self>, changed: Rc<dyn Fn()>) {
        if let Some(schema) = gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup("org.gnome.desktop.interface", true))
        {
            let settings = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
            let notify = changed.clone();
            settings.connect_changed(Some("enable-animations"), move |_, _| notify());
            self.motion_settings.replace(Some(settings));
        }
        if let Some(schema) = gio::SettingsSchemaSource::default()
            .and_then(|source| source.lookup("org.gnome.desktop.notifications", true))
        {
            let settings = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
            self.banners.set(settings.boolean("show-banners"));
            let state = Rc::downgrade(self);
            let notify = changed.clone();
            settings.connect_changed(Some("show-banners"), move |settings, _| {
                if let Some(state) = state.upgrade() {
                    state.banners.set(settings.boolean("show-banners"));
                    notify();
                }
            });
            self.settings.replace(Some(settings));
        }

        self.watch_proxy(
            changed.clone(),
            "org.gnome.ScreenSaver",
            "/org/gnome/ScreenSaver",
            "org.gnome.ScreenSaver",
            "GetActive",
            "ActiveChanged",
            true,
            |policy, value| {
                policy.unlocked.set(
                    value
                        .and_then(glib::Variant::get::<(bool,)>)
                        .is_some_and(|(locked,)| !locked),
                )
            },
        );
        self.watch_proxy(
            changed,
            "com.superiorteams.BannerRegion1",
            "/com/superiorteams/BannerRegion1",
            "com.superiorteams.BannerRegion1",
            "GetState",
            "Changed",
            false,
            |policy, value| {
                policy.region.set(
                    value
                        .and_then(glib::Variant::get::<Region>)
                        .filter(|(_, _, _, _, w, h)| *w > 0 && *h > 0),
                );
                policy.region_ready.set(true);
            },
        );
    }

    fn watch_proxy(
        self: &Rc<Self>,
        changed: Rc<dyn Fn()>,
        name: &'static str,
        path: &'static str,
        interface: &'static str,
        method: &'static str,
        signal: &'static str,
        fail_closed: bool,
        update: fn(&Policy, Option<&glib::Variant>),
    ) {
        let policy = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let mut flags = gio::DBusProxyFlags::DO_NOT_LOAD_PROPERTIES;
            if !fail_closed {
                flags |= gio::DBusProxyFlags::DO_NOT_AUTO_START;
            }
            let Ok(proxy) = gio::DBusProxy::for_bus_future(
                gio::BusType::Session,
                flags,
                None,
                name,
                path,
                interface,
            )
            .await
            else {
                if let Some(state) = policy.upgrade() {
                    update(&state, None);
                    changed();
                }
                return;
            };
            let revision = Rc::new(Cell::new(0_u64));
            let on_signal = policy.clone();
            let signal_revision = revision.clone();
            let notify = changed.clone();
            proxy.connect_local("g-signal", false, move |args| {
                if args[2].get::<String>().as_deref() == Ok(signal)
                    && let Some(policy) = on_signal.upgrade()
                {
                    signal_revision.set(signal_revision.get().wrapping_add(1));
                    let value = args[3].get::<glib::Variant>().ok();
                    update(&policy, value.as_ref());
                    notify();
                }
                None
            });

            let keep_policy = policy.clone();
            let refresh = Rc::new(move |proxy: &gio::DBusProxy| {
                let seq = revision.get().wrapping_add(1);
                revision.set(seq);
                let owner = proxy.name_owner();
                let Some(state) = policy.upgrade() else {
                    return;
                };
                if fail_closed || owner.is_none() {
                    update(&state, None);
                    changed();
                }
                if owner.is_none() && !fail_closed {
                    return;
                }
                let revision = revision.clone();
                let policy = policy.clone();
                let changed = changed.clone();
                let proxy = proxy.clone();
                glib::MainContext::default().spawn_local(async move {
                    let result = proxy
                        .call_future(method, None, gio::DBusCallFlags::NONE, 1000)
                        .await;
                    if revision.get() == seq
                        && proxy.name_owner() == owner
                        && let Some(policy) = policy.upgrade()
                    {
                        update(&policy, result.as_ref().ok());
                        changed();
                    }
                });
            });
            let owner_changed = refresh.clone();
            proxy.connect_notify_local(Some("g-name-owner"), move |proxy, _| owner_changed(proxy));
            refresh(&proxy);
            // The proxy owns the signal handlers. Its references live with the helper.
            if let Some(state) = keep_policy.upgrade() {
                state.proxies.borrow_mut().push(proxy);
            }
        });
    }
}
