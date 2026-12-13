//! `PipeWire` through its `PulseAudio` native socket interface
//! (`$XDG_RUNTIME_DIR/pulse/native`), off the UI thread.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::sync::mpsc;
use tracing::{debug, warn};

use crate::model::{
    Audio, AudioCard, AudioDevice, AudioPort, AudioStream, CardProfile, ComboJack, Command, Event,
    Failure, JackUse, Update,
};
use crate::pulse::{
    self, CardInfo, CardPortInfo, DIRECTION_INPUT, DeviceInfo, Facility, PORT_AVAILABLE_NO,
    PORT_TYPE_HEADPHONES, PORT_TYPE_HEADSET, PORT_TYPE_MIC, PORT_TYPE_SPEAKER, PulseClient,
    RecordStream, SUB_MASK_ALL_AUDIO, SinkInputInfo, SourceOutputInfo, VOLUME_NORM,
};
use crate::runtime::{Sink, drain_latest};

/// `PulseAudio`'s 100 % volume value.
const NORM: f64 = VOLUME_NORM as f64;

/// Short coalesce window for back-to-back subscribe events from the server.
const EVENT_COALESCE: Duration = Duration::from_millis(10);

fn percent_to_pa(percent: u8) -> u32 {
    (f64::from(percent) * NORM / 100.0).round() as u32
}

fn pa_to_percent(raw: u32) -> u8 {
    (f64::from(raw) * 100.0 / NORM).round().clamp(0.0, 255.0) as u8
}

/// A card's ports that matter to a combo jack, by name, found as gvc's
/// `get_headset_ports` finds them: the headphones with an availability
/// group, the inputs sharing that group, and the built-in speaker and mic.
#[derive(Debug, Default, PartialEq, Eq)]
struct JackPorts<'a> {
    headphones: Option<&'a str>,
    headset_mic: Option<&'a str>,
    headphone_mic: Option<&'a str>,
    speaker: Option<&'a str>,
    internal_mic: Option<&'a str>,
}

fn is_input_port(port: &CardPortInfo) -> bool {
    port.direction == DIRECTION_INPUT
        || port.name.starts_with("[In]")
        || port.name.contains("input")
}

fn card_jack_ports(card: &CardInfo) -> JackPorts<'_> {
    let mut found = JackPorts::default();
    for port in &card.ports {
        match port.port_type {
            PORT_TYPE_HEADPHONES if !port.availability_group.is_empty() => {
                found.headphones.get_or_insert(&port.name);
            }
            PORT_TYPE_SPEAKER => {
                found.speaker.get_or_insert(&port.name);
            }
            PORT_TYPE_MIC if port.availability_group.is_empty() && is_input_port(port) => {
                found.internal_mic.get_or_insert(&port.name);
            }
            _ => {}
        }
    }
    let group = found
        .headphones
        .and_then(|h| card.ports.iter().find(|p| p.name == h))
        .map(|h| h.availability_group.as_str());
    for port in &card.ports {
        if Some(port.availability_group.as_str()) != group || !is_input_port(port) {
            continue;
        }
        match port.port_type {
            PORT_TYPE_HEADSET => {
                found.headset_mic.get_or_insert(&port.name);
            }
            PORT_TYPE_MIC => {
                found.headphone_mic.get_or_insert(&port.name);
            }
            _ => {}
        }
    }
    found
}

fn card_jack(card: &CardInfo) -> Option<ComboJack> {
    let ports = card_jack_ports(card);
    let headphones = card
        .ports
        .iter()
        .find(|p| Some(p.name.as_str()) == ports.headphones)?;
    (ports.headset_mic.is_some() || ports.headphone_mic.is_some()).then(|| ComboJack {
        plugged: headphones.available != PORT_AVAILABLE_NO,
        headset: ports.headset_mic.is_some(),
        mic: ports.headphone_mic.is_some(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum JackAction {
    SinkPort(String, String),
    DefaultSink(String),
    SourcePort(String, String),
    DefaultSource(String),
}

/// The actions that make `card` use its jack for `what`, as gvc's
/// `gvc_mixer_control_set_headset_port` does: the port on whichever of the
/// card's outputs and inputs has it, and that device made the default.
fn use_jack<'a>(
    cards: &'a [CardInfo],
    sinks: &'a [DeviceInfo],
    sources: &'a [DeviceInfo],
    card: &str,
    what: JackUse,
) -> Vec<JackAction> {
    let Some(found) = cards.iter().find(|c| c.name == card) else {
        return Vec::new();
    };
    let ports = card_jack_ports(found);
    let (output, input) = match what {
        JackUse::Headphones => (ports.headphones, ports.internal_mic),
        JackUse::Headset => (ports.headphones, ports.headset_mic),
        JackUse::Microphone => (ports.speaker, ports.headphone_mic),
    };
    let mut actions = Vec::new();
    let pick = |devices: &'a [DeviceInfo], port: Option<&'a str>| {
        let port = port?;
        let device = devices.iter().find(|d| {
            d.properties.get("device.name").map(String::as_str) == Some(card)
                && d.ports.iter().any(|p| p.name == port)
        })?;
        Some((device, port))
    };
    if let Some((device, port)) = pick(sinks, output) {
        if device.active_port.as_deref() != Some(port) {
            actions.push(JackAction::SinkPort(device.name.clone(), port.to_owned()));
        }
        actions.push(JackAction::DefaultSink(device.name.clone()));
    }
    if let Some((device, port)) = pick(sources, input) {
        if device.active_port.as_deref() != Some(port) {
            actions.push(JackAction::SourcePort(device.name.clone(), port.to_owned()));
        }
        actions.push(JackAction::DefaultSource(device.name.clone()));
    }
    actions
}

fn card_summary(card: &CardInfo) -> AudioCard {
    let text = |key| card.properties.get(key).map(String::as_str);
    let mut profiles: Vec<CardProfile> = card
        .profiles
        .iter()
        .filter(|p| p.available && p.name != "off")
        .map(|p| CardProfile {
            name: p.name.clone(),
            label: if p.description.is_empty() {
                p.name.clone()
            } else {
                p.description.clone()
            },
        })
        .collect();
    profiles.sort_by(|a, b| a.label.cmp(&b.label));
    AudioCard {
        name: card.name.clone(),
        label: text("device.description").unwrap_or(&card.name).to_owned(),
        bluetooth: text("api.bluez5.address").map(str::to_owned),
        profiles,
        active: card.active_profile.clone(),
        jack: card_jack(card),
    }
}

fn device_positions(device: &DeviceInfo) -> Vec<String> {
    device
        .channel_map
        .iter()
        .map(|&p| pulse::channel_position_name(p).to_owned())
        .collect()
}

fn device_balance(device: &DeviceInfo) -> i8 {
    let levels: Vec<(&str, u32)> = device
        .channel_map
        .iter()
        .zip(&device.volumes)
        .map(|(&pos, &val)| (pulse::channel_position_name(pos), val))
        .collect();
    balance(&levels)
}

fn device_percent(device: &DeviceInfo) -> u8 {
    let loudest = device.volumes.iter().copied().max().unwrap_or(0);
    pa_to_percent(loudest)
}

fn is_monitor(device: &DeviceInfo) -> bool {
    device.name.ends_with(".monitor")
}

fn device_summary(device: &DeviceInfo, default: &str) -> AudioDevice {
    AudioDevice {
        id: device.name.clone(),
        label: if device.description.is_empty() {
            device.name.clone()
        } else {
            device.description.clone()
        },
        is_default: device.name == default,
        card: device.properties.get("device.name").cloned(),
        // GNOME lists only connectors that are, or may be, plugged in.
        ports: device
            .ports
            .iter()
            .filter(|p| p.available != PORT_AVAILABLE_NO)
            .map(|p| AudioPort {
                name: p.name.clone(),
                label: if p.description.is_empty() {
                    p.name.clone()
                } else {
                    p.description.clone()
                },
            })
            .collect(),
        port: device.active_port.clone(),
    }
}

fn recorder_is_meter(rec: &SourceOutputInfo) -> bool {
    rec.properties.get("application.id").map(String::as_str) == Some(METER_ID)
}

fn recorder_app(rec: &SourceOutputInfo) -> String {
    rec.properties
        .get("application.name")
        .filter(|name| !name.is_empty())
        .cloned()
        .unwrap_or_else(|| "Microphone".to_owned())
}

/// `None` for sounds that are not an application's, such as event sounds.
fn player_stream(player: &SinkInputInfo) -> Option<AudioStream> {
    let text = |key| player.properties.get(key).map(String::as_str);
    if text("media.role") == Some("event") {
        return None;
    }
    let loudest = player.volumes.iter().copied().max().unwrap_or(0);
    Some(AudioStream {
        index: player.index,
        app: text("application.name")
            .filter(|n| !n.is_empty())
            .or_else(|| text("media.name"))
            .unwrap_or("Application")
            .to_owned(),
        volume: pa_to_percent(loudest),
        muted: player.mute,
    })
}

/// The lists of one read, parsed.
struct Listing<'a> {
    sinks: &'a [DeviceInfo],
    sources: &'a [DeviceInfo],
    recorders: &'a [SourceOutputInfo],
    players: &'a [SinkInputInfo],
    cards: &'a [CardInfo],
    default_sink: &'a str,
    default_source: &'a str,
}

fn summary(listing: &Listing<'_>) -> Audio {
    let Listing {
        sinks,
        sources,
        recorders,
        players,
        cards,
        ..
    } = *listing;
    let sink = sinks.iter().find(|d| d.name == listing.default_sink);
    let source = sources
        .iter()
        .find(|d| d.name == listing.default_source && !is_monitor(d));
    let recording = recorders.iter().find(|r| {
        !r.corked
            && !recorder_is_meter(r)
            && sources
                .iter()
                .any(|s| s.index == r.source && !is_monitor(s))
    });
    Audio {
        available: !sinks.is_empty(),
        volume: sink.map_or(0, device_percent),
        muted: sink.is_some_and(|d| d.mute),
        mic_volume: source.map_or(0, device_percent),
        mic_muted: source.is_some_and(|d| d.mute),
        mic_app: recording.map(recorder_app),
        outputs: sinks
            .iter()
            .map(|d| device_summary(d, listing.default_sink))
            .collect(),
        inputs: sources
            .iter()
            .filter(|d| !is_monitor(d))
            .map(|d| device_summary(d, listing.default_source))
            .collect(),
        streams: players.iter().filter_map(player_stream).collect(),
        balance: sink.map_or(0, device_balance),
        channels: sink.map(device_positions).unwrap_or_default(),
        alert_volume: 100,
        cards: cards.iter().map(card_summary).collect(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

fn side(position: &str) -> Option<Side> {
    if position.contains("left") {
        Some(Side::Left)
    } else if position.contains("right") {
        Some(Side::Right)
    } else {
        None
    }
}

/// `PulseAudio`'s balance (`pa_cvolume_get_balance`) in percent: how much
/// quieter the left speakers are than the right, negative the other way.
fn balance(levels: &[(&str, u32)]) -> i8 {
    let mean = |wanted| {
        let side: Vec<f64> = levels
            .iter()
            .filter(|(position, _)| side(position) == Some(wanted))
            .map(|(_, value)| f64::from(*value))
            .collect();
        (!side.is_empty()).then(|| side.iter().sum::<f64>() / side.len() as f64)
    };
    let (Some(left), Some(right)) = (mean(Side::Left), mean(Side::Right)) else {
        return 0;
    };
    let balance = if left == right {
        0.0
    } else if left > right {
        right / left - 1.0
    } else {
        1.0 - left / right
    };
    (balance * 100.0).round().clamp(-100.0, 100.0) as i8
}

/// Each speaker's raw volume for `percent` on the loudest at `balance`, as
/// `pa_cvolume_set_balance` spreads it.
fn spread(positions: &[String], percent: u8, balance: i8) -> Vec<u32> {
    let loudest = f64::from(percent) * NORM / 100.0;
    let balance = f64::from(balance.clamp(-100, 100)) / 100.0;
    positions
        .iter()
        .map(|position| {
            let level = match side(position) {
                Some(Side::Left) if balance > 0.0 => loudest * (1.0 - balance),
                Some(Side::Right) if balance < 0.0 => loudest * (1.0 + balance),
                _ => loudest,
            };
            level.round() as u32
        })
        .collect()
}

/// Whether the speakers have a left and a right to balance.
fn balances(positions: &[String]) -> bool {
    let has = |wanted| positions.iter().any(|p| side(p) == Some(wanted));
    has(Side::Left) && has(Side::Right)
}

/// Where `PipeWire` keeps the volume `PulseAudio` gives the `event` role, which
/// is what GNOME's alert volume sets.
const ALERT_KEY: &str = "restore.stream.Output/Audio.media.role:Notification";

/// The JSON value `pw-metadata` prints for [`ALERT_KEY`], if it has one.
fn alert_entry(listing: &str) -> Option<&str> {
    let line = listing.lines().find(|l| l.contains(ALERT_KEY))?;
    let start = line.find("value:'")? + "value:'".len();
    let end = line.rfind("' type:")?;
    line.get(start..end)
}

/// The alert volume in percent; stream volumes are kept cubed.
fn alert_percent(entry: &str) -> Option<u8> {
    let value: serde_json::Value = serde_json::from_str(entry).ok()?;
    let linear = value.get("volume")?.as_f64()?;
    Some((linear.max(0.0).cbrt() * 100.0).round().clamp(0.0, 100.0) as u8)
}

/// `entry` with every channel at `percent`; a new stereo entry without one.
fn with_alert_volume(entry: Option<&str>, percent: u8) -> String {
    let linear = (f64::from(percent.min(100)) / 100.0).powi(3);
    let mut value = entry
        .and_then(|e| serde_json::from_str::<serde_json::Value>(e).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({ "mute": false, "channels": ["FL", "FR"] }));
    let channels = value
        .get("channels")
        .and_then(serde_json::Value::as_array)
        .map_or(2, Vec::len)
        .max(1);
    value["volume"] = linear.into();
    value["volumes"] = vec![linear; channels].into();
    value.to_string()
}

async fn run_pw_metadata(args: &[&str]) -> io::Result<String> {
    let output = tokio::process::Command::new("pw-metadata")
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ))
    }
}

async fn alert_listing() -> io::Result<String> {
    run_pw_metadata(&["-n", "route-settings", "0", ALERT_KEY]).await
}

/// Full volume when nothing was ever set, as for any new stream.
async fn read_alert_volume() -> u8 {
    match alert_listing().await {
        Ok(listing) => alert_entry(&listing).and_then(alert_percent).unwrap_or(100),
        Err(err) => {
            debug!(%err, "cannot read the alert volume");
            100
        }
    }
}

async fn set_alert_volume(percent: u8) -> io::Result<()> {
    let listing = alert_listing().await?;
    let entry = with_alert_volume(alert_entry(&listing), percent);
    let args = [
        "-n",
        "route-settings",
        "0",
        ALERT_KEY,
        &entry,
        "Spa:String:JSON",
    ];
    run_pw_metadata(&args).await.map(drop)
}

/// What the level meter's own recording is called, so it is not taken for an
/// application using the microphone.
const METER_ID: &str = "triton.level-meter";

/// Samples a second the meter reads, and how many make one reading.
const METER_RATE: usize = 8000;
const METER_CHUNK: usize = METER_RATE / 25;

/// Live capture stream over a dedicated PulseAudio socket; stopped when dropped.
struct Meter {
    stream: RecordStream,
    buffer: Vec<u8>,
}

async fn start_meter(socket: &Path) -> io::Result<Meter> {
    let stream = PulseClient::start_record_stream(
        socket,
        METER_RATE as u32,
        (METER_CHUNK * 2) as u32,
        METER_ID,
    )
    .await?;
    Ok(Meter {
        stream,
        buffer: Vec::with_capacity(METER_CHUNK * 2),
    })
}

/// The loudest sample of a chunk, on a decibel scale from -60 dB (0) to full
/// scale (100), as GNOME's level bars show it.
fn level(samples: &[u8]) -> u8 {
    let peak = samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair).unsigned_abs())
        .max()
        .unwrap_or(0);
    if peak == 0 {
        return 0;
    }
    let db = 20.0 * (f64::from(peak) / 32768.0).log10();
    ((db + 60.0) / 60.0 * 100.0).round().clamp(0.0, 100.0) as u8
}

/// The next reading; `None` once the recording ends.
async fn next_level(meter: &mut Option<Meter>) -> Option<u8> {
    let Some(meter) = meter else {
        return std::future::pending().await;
    };
    loop {
        let chunk = meter.stream.next_samples().await.ok()?;
        meter.buffer.extend_from_slice(&chunk);
        if meter.buffer.len() >= METER_CHUNK * 2 {
            let reading = level(&meter.buffer);
            meter.buffer.clear();
            return Some(reading);
        }
    }
}

/// One PulseAudio list (or server defaults) as last read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    Sinks,
    Sources,
    Recorders,
    Players,
    Cards,
    Server,
}

impl List {
    const ALL: [Self; 6] = [
        Self::Sinks,
        Self::Sources,
        Self::Recorders,
        Self::Players,
        Self::Cards,
        Self::Server,
    ];

    fn from_facility(facility: Facility) -> Option<Self> {
        match facility {
            Facility::Sink => Some(Self::Sinks),
            Facility::Source => Some(Self::Sources),
            Facility::SinkInput => Some(Self::Players),
            Facility::SourceOutput => Some(Self::Recorders),
            Facility::Card => Some(Self::Cards),
            Facility::Server => Some(Self::Server),
            Facility::Other(_) => None,
        }
    }
}

/// Each list kept cached until a subscribe event invalidates it.
#[derive(Debug, Default)]
struct Lists {
    sinks: Option<Vec<DeviceInfo>>,
    sources: Option<Vec<DeviceInfo>>,
    recorders: Option<Vec<SourceOutputInfo>>,
    players: Option<Vec<SinkInputInfo>>,
    cards: Option<Vec<CardInfo>>,
    default_sink: Option<String>,
    default_source: Option<String>,
}

impl Lists {
    fn forget(&mut self, list: List) {
        match list {
            List::Sinks => self.sinks = None,
            List::Sources => self.sources = None,
            List::Recorders => self.recorders = None,
            List::Players => self.players = None,
            List::Cards => self.cards = None,
            List::Server => {
                self.default_sink = None;
                self.default_source = None;
            }
        }
    }

    fn forget_all(&mut self) {
        *self = Self::default();
    }

    fn holds(&self, list: List) -> bool {
        match list {
            List::Sinks => self.sinks.is_some(),
            List::Sources => self.sources.is_some(),
            List::Recorders => self.recorders.is_some(),
            List::Players => self.players.is_some(),
            List::Cards => self.cards.is_some(),
            List::Server => self.default_sink.is_some() && self.default_source.is_some(),
        }
    }

    fn audio(&self) -> Option<Audio> {
        Some(summary(&Listing {
            sinks: self.sinks.as_deref()?,
            sources: self.sources.as_deref()?,
            recorders: self.recorders.as_deref()?,
            players: self.players.as_deref()?,
            cards: self.cards.as_deref()?,
            default_sink: self.default_sink.as_deref()?,
            default_source: self.default_source.as_deref()?,
        }))
    }

    fn default_sink_channels(&self) -> usize {
        let Some(name) = self.default_sink.as_deref() else {
            return 2;
        };
        self.sinks
            .as_deref()
            .and_then(|sinks| sinks.iter().find(|d| d.name == name))
            .map(|d| d.channel_map.len().max(d.volumes.len()))
            .filter(|&n| n > 0)
            .unwrap_or(2)
    }

    fn default_source_channels(&self) -> usize {
        let Some(name) = self.default_source.as_deref() else {
            return 1;
        };
        self.sources
            .as_deref()
            .and_then(|sources| sources.iter().find(|d| d.name == name))
            .map(|d| d.channel_map.len().max(d.volumes.len()))
            .filter(|&n| n > 0)
            .unwrap_or(1)
    }

    fn stream_channels(&self, index: u32) -> usize {
        self.players
            .as_deref()
            .and_then(|players| players.iter().find(|p| p.index == index))
            .map(|p| p.volumes.len())
            .filter(|&n| n > 0)
            .unwrap_or(2)
    }

    async fn read(&mut self, client: &mut PulseClient) -> io::Result<Audio> {
        for list in List::ALL {
            if self.holds(list) {
                continue;
            }
            match list {
                List::Sinks => self.sinks = Some(client.get_sinks().await?),
                List::Sources => self.sources = Some(client.get_sources().await?),
                List::Recorders => self.recorders = Some(client.get_source_outputs().await?),
                List::Players => self.players = Some(client.get_sink_inputs().await?),
                List::Cards => self.cards = Some(client.get_cards().await?),
                List::Server => {
                    let info = client.get_server_info().await?;
                    self.default_sink = Some(info.default_sink);
                    self.default_source = Some(info.default_source);
                }
            }
        }
        Ok(self.audio().unwrap_or_default())
    }
}

async fn run_command(
    client: &mut PulseClient,
    lists: &mut Lists,
    command: &Command,
    held: Option<&Audio>,
    sink_muted: bool,
) -> io::Result<()> {
    let positions = held.map_or(&[][..], |a| a.channels.as_slice());
    let balance = held.map_or(0, |a| a.balance);
    let sink_name = lists.default_sink.as_deref().unwrap_or("@DEFAULT_SINK@");
    let source_name = lists
        .default_source
        .as_deref()
        .unwrap_or("@DEFAULT_SOURCE@");

    match command {
        Command::SetBalance(balance) => {
            if !balances(positions) {
                return Ok(());
            }
            let percent = held.map_or(100, |a| a.volume);
            let vols = spread(positions, percent, *balance);
            client.set_sink_volume(sink_name, &vols).await?;
            lists.forget(List::Sinks);
            Ok(())
        }
        Command::SetAlertVolume(percent) => set_alert_volume(*percent).await,
        Command::TestSpeaker(position) => crate::sounds::test_speaker(position).await,
        Command::WatchMicLevel(_) => Ok(()),
        Command::SetVolume(percent) => {
            if sink_muted {
                client.set_sink_mute(sink_name, false).await?;
            }
            let vols = if balance != 0 && balances(positions) {
                spread(positions, *percent, balance)
            } else {
                vec![percent_to_pa(*percent); lists.default_sink_channels()]
            };
            client.set_sink_volume(sink_name, &vols).await?;
            lists.forget(List::Sinks);
            Ok(())
        }
        Command::SetMuted(muted) => {
            client.set_sink_mute(sink_name, *muted).await?;
            lists.forget(List::Sinks);
            Ok(())
        }
        Command::SetMicVolume(percent) => {
            let vols = vec![percent_to_pa(*percent); lists.default_source_channels()];
            client.set_source_volume(source_name, &vols).await?;
            lists.forget(List::Sources);
            Ok(())
        }
        Command::SetMicMuted(muted) => {
            client.set_source_mute(source_name, *muted).await?;
            lists.forget(List::Sources);
            Ok(())
        }
        Command::SetStreamVolume(index, percent) => {
            let vols = vec![percent_to_pa(*percent); lists.stream_channels(*index)];
            client.set_sink_input_volume(*index, &vols).await?;
            lists.forget(List::Players);
            Ok(())
        }
        Command::SetStreamMuted(index, muted) => {
            client.set_sink_input_mute(*index, *muted).await?;
            lists.forget(List::Players);
            Ok(())
        }
        Command::SetOutput(id) => {
            client.set_default_sink(id).await?;
            lists.forget(List::Server);
            Ok(())
        }
        Command::SetInput(id) => {
            client.set_default_source(id).await?;
            lists.forget(List::Server);
            Ok(())
        }
        Command::SetCardProfile { card, profile } => {
            client.set_card_profile(card, profile).await?;
            lists.forget(List::Cards);
            Ok(())
        }
        Command::SetPort {
            input,
            device,
            port,
        } => {
            if *input {
                client.set_source_port(device, port).await?;
                lists.forget(List::Sources);
            } else {
                client.set_sink_port(device, port).await?;
                lists.forget(List::Sinks);
            }
            Ok(())
        }
        Command::UseJack { card, what } => {
            let sinks = client.get_sinks().await?;
            let sources = client.get_sources().await?;
            let cards = client.get_cards().await?;
            for action in use_jack(&cards, &sinks, &sources, card, *what) {
                match action {
                    JackAction::SinkPort(dev, port) => client.set_sink_port(&dev, &port).await?,
                    JackAction::DefaultSink(dev) => client.set_default_sink(&dev).await?,
                    JackAction::SourcePort(dev, port) => {
                        client.set_source_port(&dev, &port).await?;
                    }
                    JackAction::DefaultSource(dev) => client.set_default_source(&dev).await?,
                }
            }
            lists.forget_all();
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Whether the default output may be muted after `command`, from what it
/// was before; anything that may change which output is the default, or
/// that failed, leaves it unknown.
fn muted_after(command: &Command, before: bool, ran: bool) -> bool {
    if !ran {
        return true;
    }
    match command {
        Command::SetMuted(muted) => *muted,
        Command::SetVolume(_) => false,
        Command::SetMicVolume(_)
        | Command::SetMicMuted(_)
        | Command::SetStreamVolume(..)
        | Command::SetStreamMuted(..)
        | Command::SetBalance(_)
        | Command::SetAlertVolume(_)
        | Command::TestSpeaker(_)
        | Command::WatchMicLevel(_)
        | Command::SetInput(_) => before,
        _ => true,
    }
}

async fn next_event(client: &mut Option<PulseClient>) -> Option<List> {
    let Some(c) = client else {
        return std::future::pending().await;
    };
    loop {
        let ev = c.next_event().await.ok()?;
        if let Some(list) = List::from_facility(ev.facility) {
            return Some(list);
        }
    }
}

/// Waits before reconnecting, doubling while the sound server stays away.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);

pub(crate) async fn run(
    socket: Option<PathBuf>,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let mut client: Option<PulseClient> = None;
    let mut retry = crate::runtime::Backoff::new(RETRY_FIRST, RETRY_MAX);
    let mut retry_at = Some(tokio::time::Instant::now());
    let mut state = crate::runtime::Shown::new(sink.clone(), Update::Audio);
    let mut lists = Lists::default();
    let mut alert_volume = None;
    let mut meter = None;
    let mut metering = false;

    loop {
        let resolved = socket.clone().or_else(pulse::default_socket);
        tokio::select! {
            () = tokio::time::sleep_until(retry_at.unwrap_or_else(tokio::time::Instant::now)),
                if retry_at.is_some() =>
            {
                retry_at = None;
                let connected = match resolved.as_deref() {
                    Some(path) => match PulseClient::connect(path).await {
                        Ok(mut c) => c.subscribe(SUB_MASK_ALL_AUDIO).await.map(|()| c),
                        Err(err) => Err(err),
                    },
                    None => Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        "no PulseAudio socket path",
                    )),
                };
                match connected {
                    Ok(c) => {
                        client = Some(c);
                        lists.forget_all();
                    }
                    Err(err) => {
                        debug!(%err, "PulseAudio socket unavailable");
                        retry_at = Some(tokio::time::Instant::now() + retry.take());
                    }
                }
            }
            event = next_event(&mut client) => {
                let Some(list) = event else {
                    warn!(?retry, "PulseAudio connection ended; reconnecting");
                    client = None;
                    alert_volume = None;
                    lists.forget_all();
                    retry_at = Some(tokio::time::Instant::now() + retry.take());
                    state.show(Audio::default());
                    continue;
                };
                retry.reset();
                lists.forget(list);
                let deadline = tokio::time::Instant::now() + EVENT_COALESCE;
                while let Ok(Some(list)) =
                    tokio::time::timeout_at(deadline, next_event(&mut client)).await
                {
                    lists.forget(list);
                }
            }
            reading = next_level(&mut meter) => {
                match reading {
                    Some(level) => sink.event(Event::MicLevel(level)),
                    None => {
                        debug!("the level meter's recording ended");
                        meter = None;
                        sink.event(Event::MicLevel(0));
                    }
                }
                continue;
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                let mut sink_muted = state.current().is_none_or(|a| a.muted);
                for command in drain_latest(command, &mut commands) {
                    match command {
                        Command::WatchMicLevel(on) => metering = on,
                        Command::SetAlertVolume(_) => alert_volume = None,
                        _ => {}
                    }
                    let ran = match client.as_mut() {
                        Some(c) => {
                            run_command(c, &mut lists, &command, state.current(), sink_muted).await
                        }
                        None => match &command {
                            Command::WatchMicLevel(_) => Ok(()),
                            Command::SetAlertVolume(p) => set_alert_volume(*p).await,
                            Command::TestSpeaker(pos) => crate::sounds::test_speaker(pos).await,
                            _ => Err(io::Error::new(
                                io::ErrorKind::NotConnected,
                                "audio server not connected",
                            )),
                        },
                    };
                    sink_muted = muted_after(&command, sink_muted, ran.is_ok());
                    if let Err(err) = ran {
                        warn!(%err, ?command, "audio command failed");
                        sink.event(Event::Failed(Failure::Sound));
                    }
                }
            }
        }

        if metering
            && meter.is_none()
            && client.is_some()
            && let Some(path) = resolved.as_deref()
        {
            meter = start_meter(path)
                .await
                .inspect_err(|err| warn!(%err, "cannot meter the microphone"))
                .ok();
        } else if !metering {
            meter = None;
        }

        let Some(c) = client.as_mut() else {
            state.show(Audio::default());
            continue;
        };
        let mut next = match lists.read(c).await {
            Ok(audio) => audio,
            Err(err) => {
                warn!(%err, "PulseAudio read failed; reconnecting");
                client = None;
                alert_volume = None;
                lists.forget_all();
                retry_at = Some(tokio::time::Instant::now() + retry.take());
                Audio::default()
            }
        };
        if next.available {
            let alert = match alert_volume {
                Some(percent) => percent,
                None => *alert_volume.insert(read_alert_volume().await),
            };
            next.alert_volume = alert;
        }
        state.show(next);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::pulse::{CardProfileInfo, PortInfo};

    fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn sample_lists(recorders: Vec<SourceOutputInfo>) -> Lists {
        Lists {
            sinks: Some(vec![
                DeviceInfo {
                    index: 54,
                    name: "speakers".into(),
                    description: "Built-in Speaker".into(),
                    channel_map: vec![1, 2], // front-left, front-right
                    volumes: vec![32_768, 42_598],
                    mute: false,
                    properties: BTreeMap::new(),
                    ports: Vec::new(),
                    active_port: None,
                },
                DeviceInfo {
                    index: 55,
                    name: "headset".into(),
                    description: String::new(),
                    channel_map: Vec::new(),
                    volumes: Vec::new(),
                    mute: true,
                    properties: BTreeMap::new(),
                    ports: Vec::new(),
                    active_port: None,
                },
            ]),
            sources: Some(vec![
                DeviceInfo {
                    index: 60,
                    name: "speakers.monitor".into(),
                    description: String::new(),
                    channel_map: Vec::new(),
                    volumes: Vec::new(),
                    mute: false,
                    properties: BTreeMap::new(),
                    ports: Vec::new(),
                    active_port: None,
                },
                DeviceInfo {
                    index: 61,
                    name: "mic".into(),
                    description: "Mic".into(),
                    channel_map: vec![0],
                    volumes: vec![65_536],
                    mute: true,
                    properties: BTreeMap::new(),
                    ports: Vec::new(),
                    active_port: None,
                },
            ]),
            recorders: Some(recorders),
            players: Some(vec![
                SinkInputInfo {
                    index: 7,
                    volumes: vec![32_768],
                    mute: false,
                    properties: props(&[("application.name", "Music")]),
                },
                SinkInputInfo {
                    index: 8,
                    volumes: Vec::new(),
                    mute: false,
                    properties: props(&[("media.role", "event")]),
                },
            ]),
            cards: Some(vec![CardInfo {
                name: "bluez_card.AA".into(),
                active_profile: "a2dp-sink-aac".into(),
                properties: props(&[
                    ("device.description", "Buds"),
                    ("api.bluez5.address", "AA:BB"),
                ]),
                profiles: vec![
                    CardProfileInfo {
                        name: "off".into(),
                        description: "Off".into(),
                        available: true,
                    },
                    CardProfileInfo {
                        name: "a2dp-sink-aac".into(),
                        description: "High Fidelity Playback (A2DP Sink, codec AAC)".into(),
                        available: true,
                    },
                    CardProfileInfo {
                        name: "a2dp-sink-ldac".into(),
                        description: "High Fidelity Playback (A2DP Sink, codec LDAC)".into(),
                        available: false,
                    },
                ],
                ports: Vec::new(),
            }]),
            default_sink: Some("speakers".into()),
            default_source: Some("mic".into()),
        }
    }

    fn jack_card() -> CardInfo {
        CardInfo {
            name: "alsa_card.pci".into(),
            active_profile: "HiFi".into(),
            properties: BTreeMap::new(),
            profiles: Vec::new(),
            ports: vec![
                CardPortInfo {
                    name: "[Out] Speaker".into(),
                    available: 0,
                    direction: 1,
                    availability_group: String::new(),
                    port_type: PORT_TYPE_SPEAKER,
                },
                CardPortInfo {
                    name: "[Out] Headphones".into(),
                    available: 2,
                    direction: 1,
                    availability_group: "Headphone Mic".into(),
                    port_type: PORT_TYPE_HEADPHONES,
                },
                CardPortInfo {
                    name: "[In] Mic1".into(),
                    available: 0,
                    direction: DIRECTION_INPUT,
                    availability_group: String::new(),
                    port_type: PORT_TYPE_MIC,
                },
                CardPortInfo {
                    name: "[In] Headset Mic".into(),
                    available: 2,
                    direction: DIRECTION_INPUT,
                    availability_group: "Headphone Mic".into(),
                    port_type: PORT_TYPE_HEADSET,
                },
                CardPortInfo {
                    name: "[In] Mic2".into(),
                    available: 2,
                    direction: DIRECTION_INPUT,
                    availability_group: "Headphone Mic".into(),
                    port_type: PORT_TYPE_MIC,
                },
            ],
        }
    }

    #[test]
    fn a_list_is_read_again_only_once_forgotten() {
        let mut lists = sample_lists(Vec::new());
        assert!(List::ALL.iter().all(|list| lists.holds(*list)));
        lists.forget(List::Players);
        assert!(!lists.holds(List::Players));
        assert!(lists.holds(List::Sinks), "the rest stay parsed");
        assert_eq!(lists.audio(), None, "not whole until it is read again");
        lists.players = Some(Vec::new());
        assert!(lists.audio().expect("whole").streams.is_empty());
    }

    #[test]
    fn unmuting_before_a_volume_is_skipped_only_when_known_unmuted() {
        assert!(!muted_after(&Command::SetVolume(40), true, true));
        assert!(muted_after(&Command::SetMuted(true), false, true));
        assert!(!muted_after(&Command::SetMicMuted(true), false, true));
        assert!(
            muted_after(&Command::SetOutput("hdmi".into()), false, true),
            "another output may be muted"
        );
        assert!(
            muted_after(&Command::SetMuted(false), false, false),
            "failed"
        );
    }

    #[test]
    fn a_jack_that_cannot_tell_headphones_from_a_headset_asks() {
        let card = jack_card();
        assert_eq!(
            card_jack(&card),
            Some(ComboJack {
                plugged: true,
                headset: true,
                mic: true
            })
        );
        // Headphones whose group holds no microphone can be told apart.
        let plain = CardInfo {
            name: "c".into(),
            active_profile: String::new(),
            properties: BTreeMap::new(),
            profiles: Vec::new(),
            ports: vec![
                CardPortInfo {
                    name: "[Out] Headphones".into(),
                    available: PORT_AVAILABLE_NO,
                    direction: 1,
                    availability_group: "Headphone".into(),
                    port_type: PORT_TYPE_HEADPHONES,
                },
                CardPortInfo {
                    name: "[In] Mic1".into(),
                    available: 0,
                    direction: DIRECTION_INPUT,
                    availability_group: String::new(),
                    port_type: PORT_TYPE_MIC,
                },
            ],
        };
        assert_eq!(card_jack(&plain), None);
    }

    #[test]
    fn using_the_jack_picks_ports_and_defaults_as_gvc_does() {
        let port = |name: &str| PortInfo {
            name: name.into(),
            description: String::new(),
            available: 2,
        };
        let sinks = vec![DeviceInfo {
            index: 1,
            name: "out".into(),
            description: String::new(),
            channel_map: Vec::new(),
            volumes: Vec::new(),
            mute: false,
            properties: props(&[("device.name", "alsa_card.pci")]),
            ports: vec![port("[Out] Speaker"), port("[Out] Headphones")],
            active_port: Some("[Out] Speaker".into()),
        }];
        let sources = vec![DeviceInfo {
            index: 2,
            name: "in".into(),
            description: String::new(),
            channel_map: Vec::new(),
            volumes: Vec::new(),
            mute: false,
            properties: props(&[("device.name", "alsa_card.pci")]),
            ports: vec![
                port("[In] Mic1"),
                port("[In] Headset Mic"),
                port("[In] Mic2"),
            ],
            active_port: Some("[In] Mic1".into()),
        }];
        let cards = vec![jack_card()];
        assert_eq!(
            use_jack(&cards, &sinks, &sources, "alsa_card.pci", JackUse::Headset),
            [
                JackAction::SinkPort("out".into(), "[Out] Headphones".into()),
                JackAction::DefaultSink("out".into()),
                JackAction::SourcePort("in".into(), "[In] Headset Mic".into()),
                JackAction::DefaultSource("in".into()),
            ]
        );
        assert_eq!(
            use_jack(
                &cards,
                &sinks,
                &sources,
                "alsa_card.pci",
                JackUse::Headphones
            ),
            [
                JackAction::SinkPort("out".into(), "[Out] Headphones".into()),
                JackAction::DefaultSink("out".into()),
                JackAction::DefaultSource("in".into()),
            ]
        );
        assert_eq!(
            use_jack(
                &cards,
                &sinks,
                &sources,
                "alsa_card.pci",
                JackUse::Microphone
            ),
            [
                JackAction::DefaultSink("out".into()),
                JackAction::SourcePort("in".into(), "[In] Mic2".into()),
                JackAction::DefaultSource("in".into()),
            ]
        );
    }

    #[test]
    fn cards_offer_the_profiles_that_can_be_used() {
        let audio = sample_lists(Vec::new()).audio().expect("audio");
        let card = audio.bluetooth_card("aa:bb").expect("the headset's card");
        assert_eq!(card.label, "Buds");
        assert_eq!(card.active, "a2dp-sink-aac");
        let names: Vec<&str> = card.profiles.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["a2dp-sink-aac"], "off and unavailable left out");
    }

    #[test]
    fn parses_default_devices_and_skips_monitors() {
        let audio = sample_lists(Vec::new()).audio().expect("audio");
        assert!(audio.available);
        assert_eq!(audio.volume, 65, "the loudest channel");
        assert!(!audio.muted);
        assert_eq!((audio.mic_volume, audio.mic_muted), (100, true));
        assert_eq!(audio.inputs.len(), 1);
        assert_eq!(audio.outputs[1].label, "headset", "falls back to the name");
        assert!(audio.outputs[0].is_default);
        assert_eq!(audio.mic_app, None);
        assert_eq!(audio.streams.len(), 1);
        assert_eq!(
            (audio.streams[0].app.as_str(), audio.streams[0].volume),
            ("Music", 50)
        );
    }

    #[test]
    fn only_live_recording_from_a_real_source_counts() {
        let app = |recorders| sample_lists(recorders).audio().expect("audio").mic_app;
        assert_eq!(
            app(vec![SourceOutputInfo {
                source: 61,
                corked: false,
                properties: props(&[("application.name", "Meet")]),
            }])
            .as_deref(),
            Some("Meet")
        );
        assert_eq!(
            app(vec![SourceOutputInfo {
                source: 61,
                corked: false,
                properties: BTreeMap::new(),
            }])
            .as_deref(),
            Some("Microphone")
        );
        assert_eq!(
            app(vec![SourceOutputInfo {
                source: 61,
                corked: true,
                properties: BTreeMap::new(),
            }]),
            None
        );
        assert_eq!(
            app(vec![SourceOutputInfo {
                source: 60,
                corked: false,
                properties: BTreeMap::new(),
            }]),
            None,
            "monitor"
        );
        assert_eq!(
            app(vec![SourceOutputInfo {
                source: 61,
                corked: false,
                properties: props(&[("application.id", METER_ID)]),
            }]),
            None,
            "the shell's own level meter"
        );
    }

    #[test]
    fn balance_is_how_much_quieter_one_side_is() {
        let audio = sample_lists(Vec::new()).audio().expect("audio");
        assert_eq!(audio.channels, ["front-left", "front-right"]);
        assert_eq!(audio.balance, 23, "left at 50 %, right at 65 %");
        assert_eq!(balance(&[("front-left", 100), ("front-right", 100)]), 0);
        assert_eq!(balance(&[("front-left", 100), ("front-right", 0)]), -100);
        assert_eq!(balance(&[("mono", 100)]), 0, "nothing to balance");
    }

    #[test]
    fn spreading_keeps_the_loudest_and_quietens_the_other_side() {
        let positions = ["front-left", "front-right", "lfe"].map(str::to_owned);
        let full = VOLUME_NORM;
        assert_eq!(spread(&positions, 100, 0), [full, full, full]);
        assert_eq!(spread(&positions, 100, 50), [full / 2, full, full]);
        assert_eq!(spread(&positions, 50, -100), [full / 2, 0, full / 2]);
        let levels = spread(&positions[..2], 80, -40);
        assert_eq!(
            balance(&[("front-left", levels[0]), ("front-right", levels[1])]),
            -40,
            "reads back as set"
        );
        assert!(balances(&positions));
        assert!(!balances(&["mono".to_owned()]));
    }

    #[test]
    fn the_alert_volume_is_the_event_role_kept_cubed() {
        let listing = "Found \"route-settings\" metadata 41\nupdate: id:0 \
            key:'restore.stream.Output/Audio.media.role:Notification' \
            value:'{\"mute\":false, \"volume\":0.125000, \"channels\":[\"FL\", \"FR\"], \
            \"volumes\":[0.125000, 0.125000]}' type:'Spa:String:JSON'";
        let entry = alert_entry(listing).expect("entry");
        assert_eq!(alert_percent(entry), Some(50));
        assert_eq!(alert_entry("Found \"route-settings\" metadata 41"), None);

        let written: serde_json::Value =
            serde_json::from_str(&with_alert_volume(Some(entry), 100)).expect("json");
        assert_eq!(written["volume"], 1.0);
        assert_eq!(written["volumes"], serde_json::json!([1.0, 1.0]));
        assert_eq!(written["mute"], false, "the rest is kept");
        let fresh = with_alert_volume(None, 0);
        assert_eq!(alert_percent(&fresh), Some(0));
    }

    #[test]
    fn the_meter_reads_the_peak_in_decibels() {
        let samples = |value: i16| value.to_le_bytes().repeat(4);
        assert_eq!(level(&samples(0)), 0);
        assert_eq!(level(&samples(i16::MAX)), 100);
        assert_eq!(level(&samples(i16::MIN)), 100);
        assert_eq!(level(&samples(328)), 33, "-40 dB");
        assert_eq!(level(&samples(32)), 0, "below -60 dB");
    }

    #[test]
    fn an_event_names_only_what_it_changed() {
        assert_eq!(List::from_facility(Facility::Sink), Some(List::Sinks));
        assert_eq!(
            List::from_facility(Facility::SourceOutput),
            Some(List::Recorders)
        );
        assert_eq!(List::from_facility(Facility::Source), Some(List::Sources));
        assert_eq!(
            List::from_facility(Facility::SinkInput),
            Some(List::Players)
        );
        assert_eq!(List::from_facility(Facility::Server), Some(List::Server));
        assert_eq!(List::from_facility(Facility::Card), Some(List::Cards));
        assert_eq!(List::from_facility(Facility::Other(5)), None);
    }
}
