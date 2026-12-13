//! MPRIS against a fake player, and audio against a fake PulseAudio socket.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{Command, Event, Failure, MediaAction};
use zbus::connection::Builder;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedObjectPath, Variant, interface};

type Log = Arc<Mutex<Vec<String>>>;
const NAME: &str = "org.mpris.MediaPlayer2.fake";

struct Root;

#[interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    #[zbus(property)]
    fn identity(&self) -> String {
        "Fake Player".into()
    }
}

struct Player {
    playing: bool,
    log: Log,
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    #[zbus(property)]
    fn playback_status(&self) -> String {
        if self.playing { "Playing" } else { "Paused" }.into()
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, Variant<'_>> {
        let track = OwnedObjectPath::try_from("/track/1").unwrap();
        HashMap::from([
            ("mpris:trackid".into(), Variant::from(track.into_inner())),
            ("xesam:title".into(), Variant::from("Song")),
            ("xesam:artist".into(), Variant::from(vec!["A", "B"])),
            ("mpris:length".into(), Variant::from(200_000_000_i64)),
            (
                "mpris:artUrl".into(),
                Variant::from("file:///tmp/a%20b.png"),
            ),
        ])
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        1_000_000
    }
    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        false
    }

    async fn play_pause(&mut self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) {
        self.playing = !self.playing;
        self.log.lock().unwrap().push("playpause".into());
        self.playback_status_changed(&emitter).await.unwrap();
    }

    fn set_position(&self, track: OwnedObjectPath, position: i64) {
        self.log
            .lock()
            .unwrap()
            .push(format!("seek {track} {position}"));
    }
}

async fn fake(address: &str, log: Log) -> zbus::Result<Connection> {
    let conn = Builder::address(address).build().await?;
    let server = conn.object_server();
    server.at("/org/mpris/MediaPlayer2", Root).await?;
    server
        .at("/org/mpris/MediaPlayer2", Player { playing: true, log })
        .await?;
    conn.request_name(NAME).await?;
    Ok(conn)
}

#[test]
fn a_player_appears_is_controlled_and_leaves() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let log: Log = Arc::default();
    let (services, mut seen) = common::start(bus.config());
    // Appears after the services are already watching.
    seen.until("start", |s| s.session.log_out);
    let player = runtime
        .block_on(fake(&bus.address, log.clone()))
        .expect("fake player");
    seen.until("the player", |s| !s.media.is_empty());
    let media = seen.state.media[0].clone();
    assert_eq!(media.app, "Fake Player");
    assert_eq!(
        (media.title.as_str(), media.artist.as_str()),
        ("Song", "A, B")
    );
    assert_eq!(media.art_path.as_deref(), Some("/tmp/a b.png"));
    assert!(media.playing && media.can_next && !media.can_previous);
    assert_eq!(media.length_us, 200_000_000);

    services.send(Command::Media(media.id.clone(), MediaAction::PlayPause));
    seen.until("paused", |s| s.media.first().is_some_and(|m| !m.playing));

    services.send(Command::SeekMedia(media.id.clone(), 42_000_000));
    eventually("seek", || {
        log.lock()
            .unwrap()
            .iter()
            .any(|e| e == "seek /track/1 42000000")
    });

    drop(player);
    seen.until("the player to leave", |s| s.media.is_empty());
    // A click that reached nobody says so.
    services.send(Command::Media(media.id, MediaAction::PlayPause));
    seen.until_event("the failure", |e| *e == Event::Failed(Failure::Media));
}

/// Minimal fake PulseAudio native protocol server over a Unix socket.
struct FakePulse {
    path: std::path::PathBuf,
    volume: Arc<Mutex<u32>>,
    reads: Log,
    writes: Log,
    events: tokio::sync::broadcast::Sender<(u32, u32)>,
    drop_first: Arc<std::sync::atomic::AtomicBool>,
    _task: std::thread::JoinHandle<()>,
}

impl FakePulse {
    fn start(dir: &std::path::Path, initial_percent: u32, drop_first: bool) -> Self {
        let path = dir.join("pulse-native");
        let volume = Arc::new(Mutex::new(65_536 * initial_percent / 100));
        let reads: Log = Arc::default();
        let writes: Log = Arc::default();
        let (events, _) = tokio::sync::broadcast::channel(16);
        let drop_first = Arc::new(std::sync::atomic::AtomicBool::new(drop_first));

        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();

        let state = (
            volume.clone(),
            reads.clone(),
            writes.clone(),
            events.clone(),
            drop_first.clone(),
        );
        let handle = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let listener = tokio::net::UnixListener::from_std(listener).unwrap();
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        break;
                    };
                    let (volume, reads, writes, events, drop_first) = state.clone();
                    tokio::spawn(async move {
                        serve_pulse_client(stream, volume, reads, writes, events, drop_first).await;
                    });
                }
            });
        });

        Self {
            path,
            volume,
            reads,
            writes,
            events,
            drop_first,
            _task: handle,
        }
    }

    fn set_percent(&self, percent: u32) {
        *self.volume.lock().unwrap() = 65_536 * percent / 100;
    }

    fn emit(&self, facility: u32, index: u32) {
        let _ = self.events.send((facility, index));
    }

    fn read_count(&self, what: &str) -> usize {
        self.reads
            .lock()
            .unwrap()
            .iter()
            .filter(|l| l.as_str() == what)
            .count()
    }

    fn writes(&self) -> Vec<String> {
        self.writes.lock().unwrap().clone()
    }
}

async fn write_pa_frame(
    stream: &mut tokio::net::UnixStream,
    payload: &[u8],
) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut hdr = [0_u8; 20];
    hdr[0..4].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    hdr[4..8].copy_from_slice(&u32::MAX.to_be_bytes());
    stream.write_all(&hdr).await?;
    stream.write_all(payload).await
}

async fn read_pa_frame(stream: &mut tokio::net::UnixStream) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut hdr = [0_u8; 20];
    stream.read_exact(&mut hdr).await?;
    let len = u32::from_be_bytes(hdr[0..4].try_into().unwrap()) as usize;
    let mut payload = vec![0_u8; len];
    stream.read_exact(&mut payload).await?;
    Ok(payload)
}

fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.push(b'L');
    buf.extend_from_slice(&v.to_be_bytes());
}

fn put_str(buf: &mut Vec<u8>, s: Option<&str>) {
    match s {
        Some(s) => {
            buf.push(b't');
            buf.extend_from_slice(s.as_bytes());
            buf.push(0);
        }
        None => buf.push(b'N'),
    }
}

fn put_device(buf: &mut Vec<u8>, index: u32, name: &str, desc: &str, vol: Option<u32>) {
    put_u32(buf, index);
    put_str(buf, Some(name));
    put_str(buf, Some(desc));
    // sample_spec: format=3, channels=1, rate=48000
    buf.push(b'a');
    buf.extend_from_slice(&[3, 1]);
    buf.extend_from_slice(&48_000_u32.to_be_bytes());
    // channel_map: mono
    buf.extend_from_slice(&[b'm', 1, 0]);
    // owner_module
    put_u32(buf, u32::MAX);
    // cvolume
    match vol {
        Some(v) => {
            buf.extend_from_slice(&[b'v', 1]);
            buf.extend_from_slice(&v.to_be_bytes());
        }
        None => buf.extend_from_slice(&[b'v', 0]),
    }
    // mute = false
    buf.push(b'0');
    // monitor_idx, monitor_name, latency, driver, flags
    put_u32(buf, u32::MAX);
    put_str(buf, None);
    buf.push(b'U');
    buf.extend_from_slice(&0_u64.to_be_bytes());
    put_str(buf, Some("pipewire"));
    put_u32(buf, 0);
    // version >= 13: empty proplist + configured_latency
    buf.extend_from_slice(b"PN");
    buf.push(b'U');
    buf.extend_from_slice(&0_u64.to_be_bytes());
    // version >= 15: base_volume, state, n_volume_steps, card
    buf.push(b'V');
    buf.extend_from_slice(&65_536_u32.to_be_bytes());
    put_u32(buf, 0);
    put_u32(buf, 65_537);
    put_u32(buf, u32::MAX);
    // version >= 16: 0 ports + null active_port
    put_u32(buf, 0);
    put_str(buf, None);
    // version >= 21/22: 0 formats
    buf.extend_from_slice(&[b'B', 0]);
}

async fn serve_pulse_client(
    mut stream: tokio::net::UnixStream,
    volume: Arc<Mutex<u32>>,
    reads: Log,
    writes: Log,
    events: tokio::sync::broadcast::Sender<(u32, u32)>,
    drop_first: Arc<std::sync::atomic::AtomicBool>,
) {
    let mut rx = events.subscribe();
    let mut subscribed = false;
    loop {
        tokio::select! {
            ev = rx.recv(), if subscribed => {
                let Ok((facility, index)) = ev else { break };
                let mut reply = Vec::new();
                put_u32(&mut reply, 66); // CMD_SUBSCRIBE_EVENT
                put_u32(&mut reply, u32::MAX);
                put_u32(&mut reply, facility);
                put_u32(&mut reply, index);
                if write_pa_frame(&mut stream, &reply).await.is_err() {
                    break;
                }
            }
            frame = read_pa_frame(&mut stream) => {
                let Ok(frame) = frame else { break };
                // Header: tag 'L' + cmd(4) + tag 'L' + req_tag(4)
                let cmd = u32::from_be_bytes(frame[1..5].try_into().unwrap());
                let tag = u32::from_be_bytes(frame[6..10].try_into().unwrap());
                let body = &frame[10..];
                let mut reply = Vec::new();
                put_u32(&mut reply, 2); // CMD_REPLY
                put_u32(&mut reply, tag);
                match cmd {
                    8 => put_u32(&mut reply, 35), // AUTH -> protocol v35
                    9 => put_u32(&mut reply, 1),  // SET_CLIENT_NAME
                    35 => {
                        // SUBSCRIBE
                        subscribed = true;
                        if drop_first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                            let _ = write_pa_frame(&mut stream, &reply).await;
                            // Let initial read finish or close right after subscribe.
                            break;
                        }
                    }
                    20 => {
                        // GET_SERVER_INFO
                        for s in ["pulseaudio", "15.0", "user", "host"] {
                            put_str(&mut reply, Some(s));
                        }
                        reply.push(b'a');
                        reply.extend_from_slice(&[3, 1]);
                        reply.extend_from_slice(&48_000_u32.to_be_bytes());
                        put_str(&mut reply, Some("speakers"));
                        put_str(&mut reply, Some("mic"));
                        put_u32(&mut reply, 0);
                        reply.extend_from_slice(&[b'm', 1, 0]);
                    }
                    22 => {
                        // GET_SINK_INFO_LIST
                        reads.lock().unwrap().push("sinks".into());
                        let vol = *volume.lock().unwrap();
                        put_device(&mut reply, 1, "speakers", "Speakers", Some(vol));
                    }
                    24 => {
                        // GET_SOURCE_INFO_LIST
                        put_device(&mut reply, 2, "mic", "", None);
                    }
                    30 => {
                        // GET_SINK_INPUT_INFO_LIST
                        reads.lock().unwrap().push("players".into());
                    }
                    32 | 89 => {} // SOURCE_OUTPUT_INFO_LIST, CARD_INFO_LIST (empty)
                    36 => {
                        // SET_SINK_VOLUME
                        writes.lock().unwrap().push("set-sink-volume".into());
                    }
                    39 => {
                        // SET_SINK_MUTE
                        let muted = body.last() == Some(&b'1');
                        writes.lock().unwrap().push(format!("set-sink-mute {muted}"));
                    }
                    44 => {
                        // SET_DEFAULT_SINK: 't' + name + '\0'
                        let name = std::str::from_utf8(&body[1..body.len() - 1]).unwrap_or("");
                        writes.lock().unwrap().push(format!("set-default-sink {name}"));
                    }
                    _ => {}
                }
                if write_pa_frame(&mut stream, &reply).await.is_err() {
                    break;
                }
            }
        }
    }
}

#[test]
fn audio_follows_events_and_writes_commands() {
    let Some(bus) = Bus::start() else { return };
    let pulse = FakePulse::start(bus.dir.path(), 40, false);
    let mut config = bus.config();
    config.pulse_socket = Some(pulse.path.clone());
    let (services, mut seen) = common::start(config);

    seen.until("volume", |s| s.audio.volume == 40);
    assert_eq!(seen.state.audio.default_output().unwrap().label, "Speakers");

    // A stream starting reads the streams, not the outputs.
    let (outputs, streams) = (pulse.read_count("sinks"), pulse.read_count("players"));
    pulse.emit(2, 3); // SinkInput #3
    eventually("the streams read", || pulse.read_count("players") > streams);

    pulse.set_percent(70);
    pulse.emit(0, 1); // Sink #1
    seen.until("the event", |s| s.audio.volume == 70);
    assert_eq!(
        pulse.read_count("sinks"),
        outputs + 1,
        "outputs read only for their own event"
    );

    services.send(Command::SetVolume(55));
    services.send(Command::SetMuted(true));
    services.send(Command::SetOutput("headset".into()));
    eventually("writes", || {
        pulse
            .writes()
            .iter()
            .any(|w| w == "set-default-sink headset")
    });
    let writes = pulse.writes();
    assert!(writes.iter().any(|w| w == "set-sink-volume"), "{writes:?}");
    assert!(
        writes.iter().any(|w| w == "set-sink-mute true"),
        "{writes:?}"
    );
}

#[test]
fn audio_comes_back_after_the_sound_server_restarts() {
    let Some(bus) = Bus::start() else { return };
    // The first connection drops right after subscribe, simulating a server restart.
    let pulse = FakePulse::start(bus.dir.path(), 40, true);
    let mut config = bus.config();
    config.pulse_socket = Some(pulse.path.clone());
    let (_services, mut seen) = common::start(config);

    eventually("first connection dropped", || {
        !pulse.drop_first.load(std::sync::atomic::Ordering::SeqCst)
    });
    seen.until("reconnected volume", |s| s.audio.volume == 40);

    pulse.set_percent(70);
    pulse.emit(0, 1); // Sink #1
    seen.until("the new subscription", |s| s.audio.volume == 70);
}
