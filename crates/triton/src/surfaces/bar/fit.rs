use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use super::*;
pub(super) type RawIsland = (Element<ShellMessage>, NodeKey, f32);

/// Cached winning fit and per-island natural widths for one output, reused
/// across identical frames (e.g. reveal slide, hover highlights, paint-only
/// media meter) without running Taffy `measure_tree` again.
#[derive(Debug, Clone)]
pub(super) struct FitCache {
    pub(super) fingerprint: u64,
    pub(super) fit: Fit,
    pub(super) left: Option<f32>,
    pub(super) centre: Vec<f32>,
    pub(super) right: Option<f32>,
}

/// Hash every input that can change any bar island's natural width or fit
/// decision on `output_name`.
pub(super) fn fingerprint(
    output_name: &str,
    state: &ShellState,
    ctx: &ViewContext<'_>,
    frame_extra_w: f32,
) -> u64 {
    let mut h = DefaultHasher::new();
    ctx.logical_size.0.hash(&mut h);
    frame_extra_w.to_bits().hash(&mut h);
    ctx.scale.to_bits().hash(&mut h);
    for section in [Section::Left, Section::Centre, Section::Right] {
        state.prefs.bar_layout.section(section).hash(&mut h);
    }
    std::mem::discriminant(&state.prefs.bar_mode).hash(&mut h);
    state.prefs.twelve_hour.hash(&mut h);
    state.imperial.hash(&mut h);
    let b = state.prefs.bar_stats;
    (b.cpu, b.cpu_temp, b.memory, b.gpu, b.disk, b.network).hash(&mut h);

    // Workspaces on this output.
    for ws in &state.workspaces {
        if ws.output == output_name {
            ws.idx.hash(&mut h);
            ws.name.hash(&mut h);
            ws.is_active.hash(&mut h);
            ws.is_urgent.hash(&mut h);
        }
    }

    // Focused title snapshot.
    title_snapshot(state, output_name).hash(&mut h);

    // Media pill.
    if let Some(player) = state.media.on_bar(&state.system.media) {
        true.hash(&mut h);
        player.id.hash(&mut h);
        player.title.hash(&mut h);
        player.artist.hash(&mut h);
        player.playing.hash(&mut h);
    } else {
        false.hash(&mut h);
    }

    // Clock (minute precision).
    let at = state.clock.timestamp(ctx.now);
    (at.as_second() / 60).hash(&mut h);
    state.clock.twelve_hour.hash(&mut h);

    // Weather.
    (state.weather.show && state.weather.place.is_some()).hash(&mut h);
    if let Some(held) = &state.system.weather {
        true.hash(&mut h);
        held.now.code.hash(&mut h);
        held.now.day.hash(&mut h);
        held.now.temperature.hash(&mut h);
        std::mem::discriminant(&state.weather.units).hash(&mut h);
    } else {
        false.hash(&mut h);
    }

    // Privacy chips.
    state.casts.len().hash(&mut h);
    state.casts.iter().any(|c| c.stoppable).hash(&mut h);
    state.system.camera_in_use.hash(&mut h);
    state.system.location_in_use.hash(&mut h);

    // Readings pills (formatted widths).
    let readings =
        crate::monitor::bar_readings(state.prefs.bar_stats, state.system.stats.as_deref());
    readings.len().hash(&mut h);
    for (device, figures) in &readings {
        device.hash(&mut h);
        figures.len().hash(&mut h);
        for f in figures {
            f.widest.hash(&mut h);
            f.text.hash(&mut h);
        }
    }

    // Tray & keyboard layout.
    state.system.tray.is_empty().hash(&mut h);
    (state.layouts.len() >= 2).hash(&mut h);
    state.layouts.get(state.layout).hash(&mut h);

    // Status pill & notifications.
    let status = state.status();
    status
        .network
        .as_ref()
        .map(std::mem::discriminant)
        .hash(&mut h);
    status.volume.hash(&mut h);
    status.battery_percent.hash(&mut h);
    status.charging.hash(&mut h);
    status.mic.hash(&mut h);
    status.do_not_disturb.hash(&mut h);
    (status.unread_notifications > 0).hash(&mut h);
    state.system.brightness.is_some().hash(&mut h);

    h.finish()
}

pub(super) struct RawParts {
    pub(super) left: Option<RawIsland>,
    pub(super) centre: Vec<RawIsland>,
    pub(super) pivot: Option<usize>,
    pub(super) right: Option<RawIsland>,
}

impl RawParts {
    /// Which halves of an output `screen` wide the corners and the centre
    /// overrun.
    pub(super) fn over(&self, screen: f32, frame_extra_w: f32) -> Side {
        let gap = metric::bar::ISLAND_GAP;
        let corner = |el: &Option<RawIsland>| {
            el.as_ref()
                .map_or(0.0, |(_, _, w)| w + frame_extra_w + metric::bar::SIDE + gap)
        };
        let left = corner(&self.left);
        let right = corner(&self.right);
        let widths: Vec<f32> = self
            .centre
            .iter()
            .map(|(_, _, w)| w + frame_extra_w)
            .collect();
        let run = |w: &[f32]| w.iter().map(|w| w + gap).sum::<f32>();
        let half = screen * 0.5;
        let (left, right) = match self.pivot.and_then(|at| Some((at, *widths.get(at)?))) {
            Some((at, pivot)) => {
                let middle = pivot * 0.5;
                (
                    left + run(&widths[..at]) + middle,
                    right + run(&widths[at + 1..]) + middle,
                )
            }
            None => {
                let middle = run(&widths) * 0.5;
                (left + middle, right + middle)
            }
        };
        Side::of(left > half, right > half)
    }
}

/// The bar's pieces, ready to be placed.
pub(super) struct Parts {
    pub(super) left: Option<Element<ShellMessage>>,
    /// The centre's islands, in order.
    pub(super) centre: Vec<Element<ShellMessage>>,
    /// The clock's place among them, which keeps the middle of the screen.
    pub(super) pivot: Option<usize>,
    pub(super) right: Option<Element<ShellMessage>>,
}

/// A half of the bar, either, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Neither,
    Left,
    Right,
    Both,
}

impl Side {
    const fn of(left: bool, right: bool) -> Self {
        match (left, right) {
            (false, false) => Self::Neither,
            (true, false) => Self::Left,
            (false, true) => Self::Right,
            (true, true) => Self::Both,
        }
    }

    const fn meets(self, other: Self) -> bool {
        match (self, other) {
            (Self::Neither, _) | (_, Self::Neither) => false,
            (Self::Both, _) | (_, Self::Both) => true,
            (a, b) => matches!(
                (a, b),
                (Self::Left, Self::Left) | (Self::Right, Self::Right)
            ),
        }
    }

    /// The half `item` takes room from: its corner's, or in the centre the
    /// clock's side it sits on; the clock itself, or a centre without one,
    /// takes from both.
    pub(super) fn holding(item: BarItem, layout: &BarLayout) -> Self {
        match layout.section_of(item) {
            None => Self::Neither,
            Some(Section::Left) => Self::Left,
            Some(Section::Right) => Self::Right,
            Some(Section::Centre) => {
                let centre = layout.section(Section::Centre);
                let at = |i: BarItem| centre.iter().position(|c| *c == i);
                match (at(item), at(BarItem::Clock)) {
                    (Some(i), Some(clock)) if i < clock => Self::Left,
                    (Some(i), Some(clock)) if i > clock => Self::Right,
                    _ => Self::Both,
                }
            }
        }
    }
}

/// How much detail the bar keeps, from all of it down.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fit {
    /// How wide the focused window's document may be; none at zero.
    pub(super) title: f32,
    pub(super) date: bool,
    pub(super) figure: bool,
    pub(super) weather: bool,
    pub(super) media: PillDetail,
}

impl Fit {
    pub(super) const FULL: Self = Self {
        title: metric::bar::TITLE_MAX,
        date: true,
        figure: true,
        weather: true,
        media: PillDetail::Full,
    };

    /// The next thing to give up from the side `over` that has run out of
    /// room: the title, the player, the date, the battery figure, the weather.
    pub(super) fn smaller(self, over: Side, layout: &BarLayout) -> Option<Self> {
        let on = |item: BarItem| Side::holding(item, layout).meets(over);
        if self.title > 0.0 && on(BarItem::Title) {
            let title = if self.title > metric::bar::TITLE_MAX * 0.5 {
                metric::bar::TITLE_MAX * 0.5
            } else {
                0.0
            };
            return Some(Self { title, ..self });
        }
        if on(BarItem::Media) {
            match self.media {
                PillDetail::Full => {
                    return Some(Self {
                        media: PillDetail::NoArtist,
                        ..self
                    });
                }
                PillDetail::NoArtist => {
                    return Some(Self {
                        media: PillDetail::Compact,
                        ..self
                    });
                }
                PillDetail::Compact => {}
            }
        }
        if self.date && on(BarItem::Clock) {
            return Some(Self {
                date: false,
                ..self
            });
        }
        if self.figure && on(BarItem::Status) {
            return Some(Self {
                figure: false,
                ..self
            });
        }
        if self.weather && on(BarItem::Weather) {
            return Some(Self {
                weather: false,
                ..self
            });
        }
        None
    }
}

/// How an island the bar has not drawn before comes in.
#[derive(Debug, Clone, Copy)]
pub(super) enum Arriving {
    /// With the bar, which has its own way in.
    Shown,
    /// Onto a bar already up: it fades in.
    Fade,
}

/// `cluster` in a box whose width springs to the cluster's, so an island
/// grows and shrinks as a chip comes and goes instead of jumping, with how far
/// the island is in.
pub(super) fn settle(
    cluster: Element<ShellMessage>,
    width: f32,
    key: NodeKey,
    section: Section,
    arriving: Arriving,
    ctx: &mut ViewContext<'_>,
) -> (Element<ShellMessage>, f32) {
    let drawn = ctx
        .anim
        .spring_px(key.child("width"), width, Spring::SPATIAL);
    let from = match arriving {
        Arriving::Shown => 1.0,
        Arriving::Fade => 0.0,
    };
    let shown = ctx
        .anim
        .animate_from(key.child("in"), from, 1.0, Motion::ENTER);
    let held = row()
        .w(drawn)
        .flex_shrink(0.0)
        .items_center()
        .clip()
        .child(cluster.flex_shrink(0.0));
    let held = match section {
        Section::Left => held,
        Section::Centre => held.justify_center(),
        Section::Right => held.justify_end(),
    };
    (held, shown)
}

pub(super) fn width_of(element: &Element<ShellMessage>, ctx: &mut ViewContext<'_>) -> f32 {
    measure_tree(element, (None, None), ctx.text).0
}

/// The centre's islands. With the clock among them it keeps the exact middle
/// and the rest grow out from it, so it stays put whatever comes and goes;
/// without, they are centred together.
pub(super) fn centre_row(
    mut islands: Vec<Element<ShellMessage>>,
    pivot: Option<usize>,
    gap: f32,
) -> Element<ShellMessage> {
    let Some(at) = pivot else {
        return row()
            .w_full()
            .items_center()
            .justify_center()
            .gap(gap)
            .children(islands);
    };
    let after = islands.split_off(at + 1);
    let clock = islands.pop();
    row()
        .w_full()
        .items_center()
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .justify_end()
                .gap(gap)
                .children(islands),
        )
        .child_opt(clock.map(|c| c.flex_shrink(0.0).m(Edges::new(0.0, gap, 0.0, gap))))
        .child(row().flex_1().min_w(0.0).gap(gap).children(after))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything `over` gives up, in turn.
    fn giving_up(over: Side) -> Vec<Fit> {
        let layout = BarLayout::default();
        std::iter::successors(Some(Fit::FULL), |fit| fit.smaller(over, &layout))
            .skip(1)
            .collect()
    }

    #[test]
    fn a_crowded_left_keeps_the_right_whole() {
        let steps = giving_up(Side::Left);
        let last = steps.last().expect("gives something up");
        assert!(last.figure && last.weather, "the right keeps its own");
        assert!(!last.date, "the clock is on both sides");
        assert_eq!(last.title, 0.0);
        assert_eq!(last.media, PillDetail::Compact);
        // The title goes before the player, and the player before the date.
        assert!(steps[0].title < metric::bar::TITLE_MAX && steps[0].media == PillDetail::Full);
        let player = steps.iter().position(|f| f.media != PillDetail::Full);
        let date = steps.iter().position(|f| !f.date);
        assert!(player < date);
    }

    #[test]
    fn a_crowded_right_keeps_the_title_and_player() {
        let last = *giving_up(Side::Right).last().expect("gives something up");
        assert_eq!(last.title, metric::bar::TITLE_MAX);
        assert_eq!(last.media, PillDetail::Full);
        assert!(!last.date && !last.figure && !last.weather);
    }
}
