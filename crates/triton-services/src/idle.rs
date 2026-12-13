//! Nobody at the machine, through `ext-idle-notify-v1`. The compositor holds
//! this back while something, such as a playing video, inhibits idling.

use std::path::{Path, PathBuf};
use std::time::Duration;

use tokio::sync::watch;
use tracing::debug;
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

use crate::model::Event;
use crate::runtime::Sink;
use crate::wire::{Failure, Wire};

/// How long without input before background input-driven polls (keyboard LEDs)
/// pause until the next key or pointer event.
const ACTIVITY_IDLE_MS: u32 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Notice {
    Wait(Idle),
    Activity,
}

/// How long without input before each wait is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdleTimes {
    /// One for each of [`IdleTimes::WAIT_MINUTES`], which the shell acts on as
    /// it is set to.
    pub waits: [Duration; IdleTimes::WAIT_MINUTES.len()],
}

impl IdleTimes {
    /// The waits on offer, in minutes.
    pub const WAIT_MINUTES: [u32; 8] = [1, 2, 4, 5, 10, 15, 30, 60];
}

impl Default for IdleTimes {
    fn default() -> Self {
        Self {
            waits: Self::WAIT_MINUTES.map(|m| Duration::from_mins(m.into())),
        }
    }
}

/// Where the user has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idle {
    /// Idle for this many minutes, one of [`IdleTimes::WAIT_MINUTES`].
    Waited(u32),
    /// Back again.
    Active,
}

struct State {
    seat: Option<wl_seat::WlSeat>,
    notifier: Option<(ExtIdleNotifierV1, u32)>,
    times: IdleTimes,
    watching: bool,
    sink: Sink,
    activity: watch::Sender<bool>,
}

impl State {
    /// Ask to be told, once there is both a seat and a notifier.
    fn watch(&mut self, queue: &QueueHandle<Self>) {
        let (false, Some(seat), Some((notifier, version))) =
            (self.watching, &self.seat, &self.notifier)
        else {
            return;
        };
        let waits = IdleTimes::WAIT_MINUTES
            .map(Idle::Waited)
            .into_iter()
            .zip(self.times.waits);
        for (step, after) in waits {
            let millis = u32::try_from(after.as_millis()).unwrap_or(u32::MAX);
            notifier.get_idle_notification(millis, seat, queue, Notice::Wait(step));
        }
        if *version >= 2 {
            notifier.get_input_idle_notification(ACTIVITY_IDLE_MS, seat, queue, Notice::Activity);
        } else {
            notifier.get_idle_notification(ACTIVITY_IDLE_MS, seat, queue, Notice::Activity);
        }
        self.watching = true;
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        if interface == wl_seat::WlSeat::interface().name && state.seat.is_none() {
            state.seat = Some(registry.bind(name, 1, queue, ()));
        } else if interface == ExtIdleNotifierV1::interface().name {
            let bound = version.min(2);
            state.notifier = Some((registry.bind(name, bound, queue, ()), bound));
        }
        state.watch(queue);
    }
}

impl Dispatch<ExtIdleNotificationV1, Notice> for State {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        notice: &Notice,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match (notice, event) {
            (Notice::Wait(step), ext_idle_notification_v1::Event::Idled) => {
                state.sink.event(Event::Idle(*step));
            }
            (Notice::Wait(_), ext_idle_notification_v1::Event::Resumed) => {
                state.sink.event(Event::Idle(Idle::Active));
            }
            (Notice::Activity, ext_idle_notification_v1::Event::Idled) => {
                let _ = state.activity.send(false);
            }
            (Notice::Activity, ext_idle_notification_v1::Event::Resumed) => {
                let _ = state.activity.send(true);
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(State: ignore wl_seat::WlSeat);
wayland_client::delegate_noop!(State: ExtIdleNotifierV1);

pub(crate) async fn run(
    socket: PathBuf,
    times: IdleTimes,
    sink: Sink,
    activity: watch::Sender<bool>,
) {
    if let Err(err) = serve(&socket, times, sink, activity).await {
        debug!(%err, "idle notification unavailable");
    }
}

async fn serve(
    socket: &Path,
    times: IdleTimes,
    sink: Sink,
    activity: watch::Sender<bool>,
) -> Result<(), Failure> {
    let mut wire: Wire<State> = Wire::connect(socket)?;
    let mut state = State {
        seat: None,
        notifier: None,
        times,
        watching: false,
        sink,
        activity,
    };
    loop {
        wire.settle(&mut state)?;
        wire.read().await?;
    }
}
