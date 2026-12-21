use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gtk::{cairo, gdk, glib, prelude::*};

use super::{emit_event, gnome::Placement};

const ENTER: Duration = Duration::from_millis(235);
const EXIT: Duration = Duration::from_millis(180);
const TRAVEL: i32 = 16;
const VISIBLE_TIME: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    WaitingForAvailablePosition,
    Entering,
    Visible,
    Interacting,
    Exiting,
}

pub(super) struct Banner {
    id: String,
    window: gtk::Window,
    surface: gtk::Fixed,
    card: gtk::Box,
    phase: Cell<Phase>,
    placed: Cell<Option<Placement>>,
    extent: Cell<(i32, i32)>,
    opacity: Cell<f64>,
    hovered: Cell<bool>,
    draft: Cell<bool>,
    focused: Cell<bool>,
    submitted: Cell<bool>,
    protected: Cell<bool>,
    pub(super) call: bool,
    pause_on_hover: bool,
    shown: Cell<bool>,
    remaining: Cell<Duration>,
    running_since: Cell<Option<Instant>>,
    latest_presentation: Instant,
    target_width: i32,
    target_height: Option<i32>,
    corner_radius: i32,
    timer: RefCell<Option<glib::SourceId>>,
    expiry: RefCell<Option<glib::SourceId>>,
    animation: Cell<u64>,
    motion: Cell<bool>,
    finish: Box<dyn Fn()>,
}

impl Banner {
    pub(super) fn new(
        id: String,
        window: gtk::Window,
        card: gtk::Box,
        wait: Duration,
        call: bool,
        pause_on_hover: bool,
        target_width: i32,
        target_height: Option<i32>,
        corner_radius: i32,
        finish: impl Fn() + 'static,
    ) -> Rc<Self> {
        let surface = gtk::Fixed::new();
        surface.put(&card, 0, 0);
        window.add(&surface);
        window.set_keep_above(false);
        let banner = Rc::new(Self {
            id,
            window,
            surface,
            card,
            phase: Cell::new(Phase::WaitingForAvailablePosition),
            placed: Cell::new(None),
            extent: Cell::new((0, 0)),
            opacity: Cell::new(0.),
            hovered: Cell::new(false),
            draft: Cell::new(false),
            focused: Cell::new(false),
            submitted: Cell::new(false),
            protected: Cell::new(false),
            call,
            pause_on_hover,
            shown: Cell::new(false),
            remaining: Cell::new(if call { wait } else { VISIBLE_TIME }),
            running_since: Cell::new(None),
            latest_presentation: Instant::now() + wait,
            target_width,
            target_height,
            corner_radius,
            timer: RefCell::new(None),
            expiry: RefCell::new(None),
            animation: Cell::new(0),
            motion: Cell::new(true),
            finish: Box::new(finish),
        });
        banner.expire_if_waiting();
        banner
    }

    pub(super) fn reconcile(self: &Rc<Self>, placement: Placement, motion: bool) {
        let disabled_motion = self.motion.replace(motion) && !motion;
        let phase = self.phase.get();
        if phase == Phase::Exiting {
            if (placement == Placement::Wait || disabled_motion) && self.window.is_mapped() {
                self.cancel_animation();
                self.animation_done(false);
            }
            return;
        }
        if self
            .placed
            .get()
            .is_some_and(|previous| previous != placement)
        {
            self.cancel_animation();
            self.pause_clock();
            self.set_input(false);
            self.window.hide();
            self.hovered.set(false);
            self.focused.set(false);
            self.placed.set(None);
            self.phase.set(Phase::WaitingForAvailablePosition);
            self.expire_if_waiting();
        }
        if self.phase.get() == Phase::Entering && disabled_motion {
            self.cancel_animation();
            self.animation_done(true);
        }
        if placement == Placement::Wait || self.phase.get() != Phase::WaitingForAvailablePosition {
            return;
        }
        self.card.show_all();
        let Some(display) = gdk::Display::default() else {
            self.fail_placement();
            return;
        };
        let Some(monitor) = display.primary_monitor().or_else(|| display.monitor(0)) else {
            self.fail_placement();
            return;
        };
        let area = monitor.workarea();
        let width = self.target_width.min(area.width() - 2 * super::SIDE_MARGIN);
        if width <= 0 {
            self.fail_placement();
            return;
        }
        let (_, preferred_height) = self.card.preferred_height_for_width(width);
        let height = self
            .target_height
            .map_or(preferred_height, |target| preferred_height.max(target));
        let surface_height = height + TRAVEL;
        let (x, y) = match placement {
            Placement::TopCenter => (area.x() + (area.width() - width) / 2, area.y()),
            Placement::BottomRight => (
                area.x() + area.width() - super::SIDE_MARGIN - width,
                area.y() + area.height() - super::SIDE_MARGIN - surface_height,
            ),
            Placement::Wait => unreachable!(),
        };
        if height <= 0 || y < area.y() || y + surface_height > area.y() + area.height() {
            self.fail_placement();
            return;
        }
        self.extent.set((width, height));
        self.placed.set(Some(placement));
        self.phase.set(Phase::Entering);
        self.surface.set_size_request(width, surface_height);
        self.card.set_size_request(width, height);
        self.window.resize(width, surface_height);
        self.paint(0.);
        gtk::prelude::WidgetExt::realize(&self.window);
        self.set_input(false);
        self.window.move_(x, y);
        self.window.show_all();
        self.animate(true);
    }

    fn fail_placement(&self) {
        self.phase.set(Phase::Exiting);
        self.cancel_expiry();
        emit_event(
            "failed",
            Some(&self.id),
            Some(serde_json::json!({"reason":"placement"})),
        );
        (self.finish)();
    }

    pub(super) fn dismiss(self: &Rc<Self>) {
        if self.phase.replace(Phase::Exiting) == Phase::Exiting {
            return;
        }
        self.cancel_expiry();
        self.pause_clock();
        self.set_input(false);
        if self.window.is_mapped() {
            self.animate(false);
        } else {
            (self.finish)();
        }
    }

    pub(super) fn hover(self: &Rc<Self>, value: bool) {
        if !self.pause_on_hover {
            return;
        }
        self.hovered.set(value);
        self.update_interaction();
    }

    pub(super) fn draft(self: &Rc<Self>, value: bool) {
        self.draft.set(value);
        self.update_interaction();
    }

    pub(super) fn focus(self: &Rc<Self>, value: bool) {
        self.focused.set(value);
        self.update_interaction();
    }

    pub(super) fn set_submitted(self: &Rc<Self>, value: bool) -> bool {
        let previous = self.submitted.replace(value);
        self.update_interaction();
        previous
    }

    fn update_interaction(self: &Rc<Self>) {
        let protected = self.draft.get() || self.focused.get() || self.submitted.get();
        if self.protected.replace(protected) != protected {
            emit_event(
                "draft",
                Some(&self.id),
                Some(serde_json::json!({"in_progress":protected})),
            );
        }
        if !matches!(self.phase.get(), Phase::Visible | Phase::Interacting) {
            return;
        }
        if (self.pause_on_hover && self.hovered.get()) || protected {
            self.phase.set(Phase::Interacting);
            self.pause_clock();
        } else {
            self.phase.set(Phase::Visible);
            self.resume_clock();
        }
    }

    fn cancel_expiry(&self) {
        if let Some(timer) = self.expiry.take() {
            timer.remove();
        }
    }

    fn expire_if_waiting(self: &Rc<Self>) {
        if self.draft.get() || self.submitted.get() || self.expiry.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        let wait = self
            .latest_presentation
            .saturating_duration_since(Instant::now());
        self.expiry
            .replace(Some(glib::timeout_add_local_once(wait, move || {
                if let Some(banner) = weak.upgrade() {
                    banner.expiry.take();
                    if matches!(
                        banner.phase.get(),
                        Phase::WaitingForAvailablePosition | Phase::Entering
                    ) && !banner.draft.get()
                        && !banner.submitted.get()
                    {
                        banner.dismiss();
                    }
                }
            })));
    }

    fn pause_clock(&self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        if let Some(started) = self.running_since.take() {
            self.remaining
                .set(self.remaining.get().saturating_sub(started.elapsed()));
        }
    }

    fn resume_clock(self: &Rc<Self>) {
        if self.timer.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.running_since.set(Some(Instant::now()));
        self.timer.replace(Some(glib::timeout_add_local_once(
            self.remaining.get(),
            move || {
                if let Some(banner) = weak.upgrade() {
                    banner.timer.take();
                    banner.dismiss();
                }
            },
        )));
    }

    fn cancel_animation(&self) -> u64 {
        let sequence = self.animation.get().wrapping_add(1);
        self.animation.set(sequence);
        sequence
    }

    fn paint(&self, opacity: f64) {
        let previous = self.opacity.replace(opacity);
        self.card.set_opacity(opacity);
        let offset = |progress: f64| (progress * f64::from(TRAVEL)).round() as i32;
        let y = offset(opacity);
        if y != offset(previous) {
            self.surface.move_(&self.card, 0, y);
        }
    }

    fn set_input(&self, enabled: bool) {
        let Some(window) = self.window.window() else {
            return;
        };
        let region = if enabled {
            let (width, height) = self.extent.get();
            let radius = self.corner_radius.min(width / 2).min(height / 2);
            let strips = (0..height)
                .map(|y| {
                    let dy = (radius - y.min(height - 1 - y) - 1).max(0);
                    let inset = radius - f64::from(radius * radius - dy * dy).sqrt().floor() as i32;
                    cairo::RectangleInt::new(inset, y + TRAVEL, width - 2 * inset, 1)
                })
                .collect::<Vec<_>>();
            cairo::Region::create_rectangles(&strips)
        } else {
            cairo::Region::create()
        };
        window.input_shape_combine_region(&region, 0, 0);
    }

    fn animate(self: &Rc<Self>, entering: bool) {
        let sequence = self.cancel_animation();
        let animations = gtk::Settings::default()
            .is_some_and(|settings| settings.property::<bool>("gtk-enable-animations"));
        if !animations || !self.motion.get() {
            if entering {
                self.paint(1.);
                let weak = Rc::downgrade(self);
                self.window.add_tick_callback(move |_, _| {
                    if let Some(banner) = weak
                        .upgrade()
                        .filter(|banner| banner.animation.get() == sequence)
                    {
                        banner.animation_done(true);
                    }
                    glib::ControlFlow::Break
                });
            } else {
                self.animation_done(false);
            }
            return;
        }
        let weak = Rc::downgrade(self);
        let start = Cell::new(None);
        let from = self.opacity.get();
        let duration = if entering { ENTER } else { EXIT };
        self.window.add_tick_callback(move |_, clock| {
            let Some(banner) = weak
                .upgrade()
                .filter(|banner| banner.animation.get() == sequence)
            else {
                return glib::ControlFlow::Break;
            };
            let now = clock.frame_time();
            let beginning = start.get().unwrap_or_else(|| {
                start.set(Some(now));
                now
            });
            let t = ((now - beginning) as f64 / duration.as_micros() as f64).clamp(0., 1.);
            let opacity = if entering {
                1. - (1. - t).powi(3)
            } else {
                from * (1. - t.powi(3))
            };
            banner.paint(opacity);
            if t < 1. {
                glib::ControlFlow::Continue
            } else {
                banner.animation_done(entering);
                glib::ControlFlow::Break
            }
        });
    }

    fn animation_done(self: &Rc<Self>, entering: bool) {
        if entering {
            self.paint(1.);
            self.set_input(true);
            self.phase.set(Phase::Visible);
            // The pointer can already be over the card when its X11 input
            // region becomes active. There need not be a new crossing event.
            if let Some(window) = self.window.window()
                && let Some(pointer) = window
                    .display()
                    .default_seat()
                    .and_then(|seat| seat.pointer())
            {
                let (_, x, y, _) = window.device_position(&pointer);
                let (width, height) = self.extent.get();
                if self.pause_on_hover {
                    self.hovered
                        .set((0..width).contains(&x) && (TRAVEL..TRAVEL + height).contains(&y));
                }
            }
            self.cancel_expiry();
            let event = if self.shown.replace(true) {
                "resumed"
            } else {
                "shown"
            };
            emit_event(event, Some(&self.id), None);
            self.update_interaction();
        } else {
            self.window.hide();
            (self.finish)();
        }
    }
}

impl Drop for Banner {
    fn drop(&mut self) {
        self.pause_clock();
        self.cancel_expiry();
    }
}
