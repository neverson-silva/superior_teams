use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, globals::GlobalListContents, protocol::wl_registry,
};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::{
    Capability, Event, ExtBackgroundEffectManagerV1,
};

pub(crate) enum BackgroundBlur {
    Wayland,
}
impl BackgroundBlur {
    pub(crate) fn for_window(window: &Window) -> Option<Self> {
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Wayland(_) => Some(Self::Wayland),
            _ => None,
        }
    }

    pub(crate) fn prepare(self) -> bool {
        match self {
            Self::Wayland => wayland_supports_blur().unwrap_or(false),
        }
    }
}

fn wayland_supports_blur() -> Option<bool> {
    // Query on a separate connection so GPUI retains ownership of its event queue.
    // Do not take ownership of any inherited compositor socket.
    if std::env::var_os("WAYLAND_SOCKET").is_some() {
        return None;
    }
    let connection = Connection::connect_to_env().ok()?;
    let (globals, mut queue) =
        wayland_client::globals::registry_queue_init::<BlurCapabilities>(&connection).ok()?;

    // GPUI prefers the standard protocol when both are advertised.
    let Ok(manager) =
        globals.bind::<ExtBackgroundEffectManagerV1, _, _>(&queue.handle(), 1..=1, ())
    else {
        return Some(globals.contents().with_list(|globals| {
            globals.iter().any(|global| {
                global.interface == "org_kde_kwin_blur_manager" && global.version >= 1
            })
        }));
    };
    let mut capabilities = BlurCapabilities::default();
    queue.roundtrip(&mut capabilities).ok()?;
    manager.destroy();
    Some(capabilities.blur)
}

#[derive(Default)]
struct BlurCapabilities {
    blur: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for BlurCapabilities {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for BlurCapabilities {
    fn event(
        state: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Event::Capabilities { flags } = event {
            let bits = match flags {
                WEnum::Value(flags) => flags.bits(),
                WEnum::Unknown(bits) => bits,
            };
            state.blur = bits & Capability::Blur.bits() != 0;
        }
    }
}
