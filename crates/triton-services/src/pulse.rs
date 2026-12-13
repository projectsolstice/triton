//! Pure-Rust PulseAudio native socket protocol client (`$XDG_RUNTIME_DIR/pulse/native`).
//!
//! Speaks the `pstream` + `tagstruct` wire format directly over a Unix domain
//! socket to `pipewire-pulse` or `pulseaudio`, replacing `pactl` and `parec`
//! subprocesses without requiring C headers or `-devel` packages.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::{Path, PathBuf};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

/// Protocol version we advertise (matches libpulse 15+ and PipeWire 1.x).
const CLIENT_VERSION: u32 = 35;
const VERSION_MASK: u32 = 0xFFFF;
const FRAME_HEADER_LEN: usize = 20;
const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;
const COMMAND_CHANNEL: u32 = u32::MAX;
const EVENT_TAG: u32 = u32::MAX;
const INVALID_INDEX: u32 = u32::MAX;

/// `PulseAudio`'s 100 % (`PA_VOLUME_NORM`) value.
pub(crate) const VOLUME_NORM: u32 = 65_536;

// Command opcodes (`pa_command_t` in PulseAudio's `src/pulsecore/native-common.h`).
const CMD_ERROR: u32 = 0;
const CMD_REPLY: u32 = 2;
const CMD_CREATE_RECORD_STREAM: u32 = 5;
const CMD_AUTH: u32 = 8;
const CMD_SET_CLIENT_NAME: u32 = 9;
const CMD_GET_SERVER_INFO: u32 = 20;
const CMD_GET_SINK_INFO_LIST: u32 = 22;
const CMD_GET_SOURCE_INFO_LIST: u32 = 24;
const CMD_GET_SINK_INPUT_INFO_LIST: u32 = 30;
const CMD_GET_SOURCE_OUTPUT_INFO_LIST: u32 = 32;
const CMD_SUBSCRIBE: u32 = 35;
const CMD_SET_SINK_VOLUME: u32 = 36;
const CMD_SET_SINK_INPUT_VOLUME: u32 = 37;
const CMD_SET_SOURCE_VOLUME: u32 = 38;
const CMD_SET_SINK_MUTE: u32 = 39;
const CMD_SET_SOURCE_MUTE: u32 = 40;
const CMD_SET_DEFAULT_SINK: u32 = 44;
const CMD_SET_DEFAULT_SOURCE: u32 = 45;
const CMD_SUBSCRIBE_EVENT: u32 = 66;
const CMD_SET_SINK_INPUT_MUTE: u32 = 69;
const CMD_GET_CARD_INFO_LIST: u32 = 89;
const CMD_SET_CARD_PROFILE: u32 = 90;
const CMD_SET_SINK_PORT: u32 = 96;
const CMD_SET_SOURCE_PORT: u32 = 97;

// Subscription masks (`pa_subscription_mask_t`).
pub(crate) const SUB_MASK_SINK: u32 = 0x0001;
pub(crate) const SUB_MASK_SOURCE: u32 = 0x0002;
pub(crate) const SUB_MASK_SINK_INPUT: u32 = 0x0004;
pub(crate) const SUB_MASK_SOURCE_OUTPUT: u32 = 0x0008;
pub(crate) const SUB_MASK_CARD: u32 = 0x0080;
pub(crate) const SUB_MASK_SERVER: u32 = 0x0200;
pub(crate) const SUB_MASK_ALL_AUDIO: u32 = SUB_MASK_SINK
    | SUB_MASK_SOURCE
    | SUB_MASK_SINK_INPUT
    | SUB_MASK_SOURCE_OUTPUT
    | SUB_MASK_CARD
    | SUB_MASK_SERVER;

// Subscription event facilities (`pa_subscription_event_type_t & 0x000F`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Facility {
    Sink,
    Source,
    SinkInput,
    SourceOutput,
    Server,
    Card,
    Other(u32),
}

impl Facility {
    fn from_event_type(event_type: u32) -> Self {
        match event_type & 0x000F {
            0 => Self::Sink,
            1 => Self::Source,
            2 => Self::SinkInput,
            3 => Self::SourceOutput,
            7 => Self::Server,
            9 => Self::Card,
            other => Self::Other(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SubscribeEvent {
    pub facility: Facility,
    pub index: u32,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ServerInfo {
    pub default_sink: String,
    pub default_source: String,
}

#[derive(Debug, Clone)]
pub(crate) struct PortInfo {
    pub name: String,
    pub description: String,
    /// `0` = unknown, `1` = not available, `2` = available.
    pub available: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct DeviceInfo {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub channel_map: Vec<u8>,
    pub volumes: Vec<u32>,
    pub mute: bool,
    pub properties: BTreeMap<String, String>,
    pub ports: Vec<PortInfo>,
    pub active_port: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct SinkInputInfo {
    pub index: u32,
    pub volumes: Vec<u32>,
    pub mute: bool,
    pub properties: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub(crate) struct SourceOutputInfo {
    pub source: u32,
    pub corked: bool,
    pub properties: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub(crate) struct CardProfileInfo {
    pub name: String,
    pub description: String,
    pub available: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct CardPortInfo {
    pub name: String,
    /// `0` = unknown, `1` = not available, `2` = available.
    pub available: u32,
    /// `1` = output, `2` = input.
    pub direction: u8,
    pub availability_group: String,
    /// `pa_device_port_type_t`: 2=Speaker, 3=Headphones, 5=Mic, 6=Headset.
    pub port_type: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct CardInfo {
    pub name: String,
    pub properties: BTreeMap<String, String>,
    pub profiles: Vec<CardProfileInfo>,
    pub active_profile: String,
    pub ports: Vec<CardPortInfo>,
}

pub(crate) const PORT_AVAILABLE_NO: u32 = 1;
pub(crate) const DIRECTION_INPUT: u8 = 2;
pub(crate) const PORT_TYPE_SPEAKER: u32 = 2;
pub(crate) const PORT_TYPE_HEADPHONES: u32 = 3;
pub(crate) const PORT_TYPE_MIC: u32 = 5;
pub(crate) const PORT_TYPE_HEADSET: u32 = 6;

/// Map `pa_channel_position_t` to the canonical PulseAudio / PipeWire name.
pub(crate) fn channel_position_name(pos: u8) -> &'static str {
    match pos {
        0 => "mono",
        1 => "front-left",
        2 => "front-right",
        3 => "front-center",
        4 => "rear-center",
        5 => "rear-left",
        6 => "rear-right",
        7 => "lfe",
        8 => "front-left-of-center",
        9 => "front-right-of-center",
        10 => "side-left",
        11 => "side-right",
        44 => "top-center",
        45 => "top-front-left",
        46 => "top-front-right",
        47 => "top-front-center",
        48 => "top-rear-left",
        49 => "top-rear-right",
        50 => "top-rear-center",
        _ => "aux",
    }
}

/// Default PulseAudio native Unix socket path (`$PULSE_SERVER` or `$XDG_RUNTIME_DIR/pulse/native`).
pub(crate) fn default_socket() -> Option<PathBuf> {
    if let Ok(server) = std::env::var("PULSE_SERVER") {
        if let Some(path) = server.strip_prefix("unix:") {
            return Some(PathBuf::from(path));
        }
        if server.starts_with('/') {
            return Some(PathBuf::from(server));
        }
    }
    std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("pulse/native"))
}

/// Read the 256-byte PulseAudio auth cookie if present; otherwise 256 zero bytes
/// (which `pipewire-pulse` accepts on local Unix sockets).
fn read_cookie() -> [u8; 256] {
    let mut candidates = Vec::new();
    if let Ok(path) = std::env::var("PULSE_COOKIE") {
        candidates.push(PathBuf::from(path));
    }
    if let Some(dir) = crate::xdg::config_home() {
        candidates.push(dir.join("pulse/cookie"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(home).join(".pulse-cookie"));
    }
    for path in candidates {
        if let Ok(bytes) = std::fs::read(&path)
            && bytes.len() == 256
        {
            let mut cookie = [0_u8; 256];
            cookie.copy_from_slice(&bytes);
            return cookie;
        }
    }
    [0_u8; 256]
}

// ── Tagstruct encoder ────────────────────────────────────────────────────────

pub(crate) struct TagWriter {
    buf: Vec<u8>,
}

impl TagWriter {
    pub(crate) fn new() -> Self {
        Self {
            buf: Vec::with_capacity(128),
        }
    }

    pub(crate) fn command(cmd: u32, tag: u32) -> Self {
        let mut w = Self::new();
        w.put_u32(cmd);
        w.put_u32(tag);
        w
    }

    pub(crate) fn put_u32(&mut self, v: u32) {
        self.buf.push(b'L');
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub(crate) fn put_u8(&mut self, v: u8) {
        self.buf.push(b'B');
        self.buf.push(v);
    }

    pub(crate) fn put_bool(&mut self, v: bool) {
        self.buf.push(if v { b'1' } else { b'0' });
    }

    pub(crate) fn put_string(&mut self, s: Option<&str>) {
        match s {
            Some(s) => {
                self.buf.push(b't');
                self.buf.extend_from_slice(s.as_bytes());
                self.buf.push(0);
            }
            None => self.buf.push(b'N'),
        }
    }

    pub(crate) fn put_arbitrary(&mut self, data: &[u8]) {
        self.buf.push(b'x');
        self.buf
            .extend_from_slice(&(data.len() as u32).to_be_bytes());
        self.buf.extend_from_slice(data);
    }

    pub(crate) fn put_sample_spec(&mut self, format: u8, channels: u8, rate: u32) {
        self.buf.push(b'a');
        self.buf.push(format);
        self.buf.push(channels);
        self.buf.extend_from_slice(&rate.to_be_bytes());
    }

    pub(crate) fn put_channel_map(&mut self, map: &[u8]) {
        self.buf.push(b'm');
        self.buf.push(map.len() as u8);
        self.buf.extend_from_slice(map);
    }

    pub(crate) fn put_cvolume(&mut self, volumes: &[u32]) {
        self.buf.push(b'v');
        self.buf.push(volumes.len() as u8);
        for &v in volumes {
            self.buf.extend_from_slice(&v.to_be_bytes());
        }
    }

    pub(crate) fn put_proplist(&mut self, props: &[(&str, &str)]) {
        self.buf.push(b'P');
        for &(k, v) in props {
            self.put_string(Some(k));
            let mut val = Vec::with_capacity(v.len() + 1);
            val.extend_from_slice(v.as_bytes());
            val.push(0);
            self.put_u32(val.len() as u32);
            self.put_arbitrary(&val);
        }
        self.put_string(None);
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

// ── Tagstruct decoder ────────────────────────────────────────────────────────

pub(crate) struct TagReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> TagReader<'a> {
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.buf.len())
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "truncated tagstruct"))?;
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn expect_tag(&mut self, expected: u8) -> io::Result<()> {
        let got = self.take(1)?[0];
        if got != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("expected tag 0x{expected:02x}, got 0x{got:02x}"),
            ));
        }
        Ok(())
    }

    pub(crate) fn get_u32(&mut self) -> io::Result<u32> {
        self.expect_tag(b'L')?;
        let b: [u8; 4] = self.take(4)?.try_into().expect("4 bytes");
        Ok(u32::from_be_bytes(b))
    }

    pub(crate) fn get_u8(&mut self) -> io::Result<u8> {
        self.expect_tag(b'B')?;
        Ok(self.take(1)?[0])
    }

    fn get_s64(&mut self) -> io::Result<i64> {
        self.expect_tag(b'r')?;
        let b: [u8; 8] = self.take(8)?.try_into().expect("8 bytes");
        Ok(i64::from_be_bytes(b))
    }

    fn get_usec(&mut self) -> io::Result<u64> {
        self.expect_tag(b'U')?;
        let b: [u8; 8] = self.take(8)?.try_into().expect("8 bytes");
        Ok(u64::from_be_bytes(b))
    }

    fn get_volume(&mut self) -> io::Result<u32> {
        self.expect_tag(b'V')?;
        let b: [u8; 4] = self.take(4)?.try_into().expect("4 bytes");
        Ok(u32::from_be_bytes(b))
    }

    pub(crate) fn get_bool(&mut self) -> io::Result<bool> {
        match self.take(1)?[0] {
            b'1' => Ok(true),
            b'0' => Ok(false),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("expected bool tag, got 0x{other:02x}"),
            )),
        }
    }

    pub(crate) fn get_string(&mut self) -> io::Result<Option<String>> {
        match self.take(1)?[0] {
            b'N' => Ok(None),
            b't' => {
                let rel = self.buf[self.pos..]
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::UnexpectedEof, "unterminated string")
                    })?;
                let bytes = &self.buf[self.pos..self.pos + rel];
                self.pos += rel + 1;
                Ok(Some(String::from_utf8_lossy(bytes).into_owned()))
            }
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("expected string tag, got 0x{other:02x}"),
            )),
        }
    }

    pub(crate) fn get_arbitrary(&mut self) -> io::Result<&'a [u8]> {
        self.expect_tag(b'x')?;
        let b: [u8; 4] = self.take(4)?.try_into().expect("4 bytes");
        let len = u32::from_be_bytes(b) as usize;
        self.take(len)
    }

    fn skip_sample_spec(&mut self) -> io::Result<()> {
        self.expect_tag(b'a')?;
        let _ = self.take(6)?;
        Ok(())
    }

    pub(crate) fn get_channel_map(&mut self) -> io::Result<Vec<u8>> {
        self.expect_tag(b'm')?;
        let n = self.take(1)?[0] as usize;
        Ok(self.take(n)?.to_vec())
    }

    pub(crate) fn get_cvolume(&mut self) -> io::Result<Vec<u32>> {
        self.expect_tag(b'v')?;
        let n = self.take(1)?[0] as usize;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let b: [u8; 4] = self.take(4)?.try_into().expect("4 bytes");
            out.push(u32::from_be_bytes(b));
        }
        Ok(out)
    }

    pub(crate) fn get_proplist(&mut self) -> io::Result<BTreeMap<String, String>> {
        self.expect_tag(b'P')?;
        let mut map = BTreeMap::new();
        while let Some(key) = self.get_string()? {
            let _len = self.get_u32()?;
            let raw = self.get_arbitrary()?;
            let trimmed = raw.strip_suffix(&[0]).unwrap_or(raw);
            map.insert(key, String::from_utf8_lossy(trimmed).into_owned());
        }
        Ok(map)
    }

    fn skip_format_info(&mut self) -> io::Result<()> {
        self.expect_tag(b'f')?;
        let _encoding = self.get_u8()?;
        let _props = self.get_proplist()?;
        Ok(())
    }
}

// ── Cancel-safe frame reader ─────────────────────────────────────────────────

struct FrameReader {
    header: [u8; FRAME_HEADER_LEN],
    header_len: usize,
    payload: Vec<u8>,
    payload_len: usize,
    channel: u32,
}

impl FrameReader {
    fn new() -> Self {
        Self {
            header: [0; FRAME_HEADER_LEN],
            header_len: 0,
            payload: Vec::new(),
            payload_len: 0,
            channel: 0,
        }
    }

    /// Cancel-safe read of the next `(channel, payload)` frame.
    async fn read_frame(&mut self, stream: &mut UnixStream) -> io::Result<(u32, Vec<u8>)> {
        while self.header_len < FRAME_HEADER_LEN {
            let n = stream.read(&mut self.header[self.header_len..]).await?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "PulseAudio socket closed",
                ));
            }
            self.header_len += n;
            if self.header_len == FRAME_HEADER_LEN {
                let len =
                    u32::from_be_bytes(self.header[0..4].try_into().expect("4 bytes")) as usize;
                if len > MAX_FRAME_LEN {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("PulseAudio frame too large: {len}"),
                    ));
                }
                self.channel = u32::from_be_bytes(self.header[4..8].try_into().expect("4 bytes"));
                self.payload = vec![0; len];
                self.payload_len = 0;
            }
        }
        while self.payload_len < self.payload.len() {
            let n = stream.read(&mut self.payload[self.payload_len..]).await?;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "PulseAudio socket closed mid-frame",
                ));
            }
            self.payload_len += n;
        }
        self.header_len = 0;
        self.payload_len = 0;
        let payload = std::mem::take(&mut self.payload);
        Ok((self.channel, payload))
    }
}

pub(crate) async fn write_command_frame(stream: &mut UnixStream, payload: &[u8]) -> io::Result<()> {
    let mut header = [0_u8; FRAME_HEADER_LEN];
    header[0..4].copy_from_slice(&(payload.len() as u32).to_be_bytes());
    header[4..8].copy_from_slice(&COMMAND_CHANNEL.to_be_bytes());
    stream.write_all(&header).await?;
    stream.write_all(payload).await?;
    Ok(())
}

// ── Client ───────────────────────────────────────────────────────────────────

pub(crate) struct PulseClient {
    stream: UnixStream,
    reader: FrameReader,
    version: u32,
    next_tag: u32,
    pending_events: VecDeque<SubscribeEvent>,
}

impl PulseClient {
    /// Connect to `socket`, authenticate, and register the client name.
    pub(crate) async fn connect(socket: &Path) -> io::Result<Self> {
        let stream = UnixStream::connect(socket).await?;
        let mut client = Self {
            stream,
            reader: FrameReader::new(),
            version: CLIENT_VERSION,
            next_tag: 1,
            pending_events: VecDeque::new(),
        };

        let cookie = read_cookie();
        let tag = client.alloc_tag();
        let mut w = TagWriter::command(CMD_AUTH, tag);
        w.put_u32(CLIENT_VERSION);
        w.put_arbitrary(&cookie);
        let reply = client.send_and_wait(tag, w.into_bytes()).await?;
        let mut r = TagReader::new(&reply);
        let server_version = r.get_u32()? & VERSION_MASK;
        client.version = CLIENT_VERSION.min(server_version);

        let tag = client.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_CLIENT_NAME, tag);
        w.put_proplist(&[
            ("application.name", "Triton"),
            ("application.id", "org.triton.Shell"),
        ]);
        let _ = client.send_and_wait(tag, w.into_bytes()).await?;
        Ok(client)
    }

    fn alloc_tag(&mut self) -> u32 {
        let tag = self.next_tag;
        self.next_tag = self.next_tag.wrapping_add(1).max(1);
        tag
    }

    async fn send_and_wait(&mut self, expected_tag: u32, payload: Vec<u8>) -> io::Result<Vec<u8>> {
        write_command_frame(&mut self.stream, &payload).await?;
        loop {
            let (channel, frame) = self.reader.read_frame(&mut self.stream).await?;
            if channel != COMMAND_CHANNEL {
                continue;
            }
            let mut r = TagReader::new(&frame);
            let cmd = r.get_u32()?;
            let tag = r.get_u32()?;
            if cmd == CMD_SUBSCRIBE_EVENT && tag == EVENT_TAG {
                if let (Ok(event_type), Ok(index)) = (r.get_u32(), r.get_u32()) {
                    self.pending_events.push_back(SubscribeEvent {
                        facility: Facility::from_event_type(event_type),
                        index,
                    });
                }
                continue;
            }
            if tag != expected_tag {
                continue;
            }
            if cmd == CMD_ERROR {
                let code = r.get_u32().unwrap_or(0);
                return Err(io::Error::other(format!("PulseAudio error {code}")));
            }
            if cmd == CMD_REPLY {
                return Ok(frame[r.pos..].to_vec());
            }
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected PulseAudio reply opcode {cmd}"),
            ));
        }
    }

    pub(crate) async fn subscribe(&mut self, mask: u32) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SUBSCRIBE, tag);
        w.put_u32(mask);
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    /// Wait for the next subscription event. Cancel-safe for `tokio::select!`.
    pub(crate) async fn next_event(&mut self) -> io::Result<SubscribeEvent> {
        if let Some(ev) = self.pending_events.pop_front() {
            return Ok(ev);
        }
        loop {
            let (channel, frame) = self.reader.read_frame(&mut self.stream).await?;
            if channel != COMMAND_CHANNEL {
                continue;
            }
            let mut r = TagReader::new(&frame);
            let cmd = r.get_u32()?;
            let tag = r.get_u32()?;
            if cmd == CMD_SUBSCRIBE_EVENT && tag == EVENT_TAG {
                let event_type = r.get_u32()?;
                let index = r.get_u32()?;
                return Ok(SubscribeEvent {
                    facility: Facility::from_event_type(event_type),
                    index,
                });
            }
        }
    }

    pub(crate) async fn get_server_info(&mut self) -> io::Result<ServerInfo> {
        let tag = self.alloc_tag();
        let w = TagWriter::command(CMD_GET_SERVER_INFO, tag);
        let reply = self.send_and_wait(tag, w.into_bytes()).await?;
        let mut r = TagReader::new(&reply);
        let _package_name = r.get_string()?;
        let _package_version = r.get_string()?;
        let _user_name = r.get_string()?;
        let _host_name = r.get_string()?;
        r.skip_sample_spec()?;
        let default_sink = r.get_string()?.unwrap_or_default();
        let default_source = r.get_string()?.unwrap_or_default();
        Ok(ServerInfo {
            default_sink,
            default_source,
        })
    }

    pub(crate) async fn get_sinks(&mut self) -> io::Result<Vec<DeviceInfo>> {
        let tag = self.alloc_tag();
        let w = TagWriter::command(CMD_GET_SINK_INFO_LIST, tag);
        let reply = self.send_and_wait(tag, w.into_bytes()).await?;
        parse_device_list(&reply, self.version, false)
    }

    pub(crate) async fn get_sources(&mut self) -> io::Result<Vec<DeviceInfo>> {
        let tag = self.alloc_tag();
        let w = TagWriter::command(CMD_GET_SOURCE_INFO_LIST, tag);
        let reply = self.send_and_wait(tag, w.into_bytes()).await?;
        parse_device_list(&reply, self.version, true)
    }

    pub(crate) async fn get_sink_inputs(&mut self) -> io::Result<Vec<SinkInputInfo>> {
        let tag = self.alloc_tag();
        let w = TagWriter::command(CMD_GET_SINK_INPUT_INFO_LIST, tag);
        let reply = self.send_and_wait(tag, w.into_bytes()).await?;
        parse_sink_input_list(&reply, self.version)
    }

    pub(crate) async fn get_source_outputs(&mut self) -> io::Result<Vec<SourceOutputInfo>> {
        let tag = self.alloc_tag();
        let w = TagWriter::command(CMD_GET_SOURCE_OUTPUT_INFO_LIST, tag);
        let reply = self.send_and_wait(tag, w.into_bytes()).await?;
        parse_source_output_list(&reply, self.version)
    }

    pub(crate) async fn get_cards(&mut self) -> io::Result<Vec<CardInfo>> {
        let tag = self.alloc_tag();
        let w = TagWriter::command(CMD_GET_CARD_INFO_LIST, tag);
        let reply = self.send_and_wait(tag, w.into_bytes()).await?;
        parse_card_list(&reply, self.version)
    }

    pub(crate) async fn set_sink_volume(&mut self, name: &str, volumes: &[u32]) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_SINK_VOLUME, tag);
        w.put_u32(INVALID_INDEX);
        w.put_string(Some(name));
        w.put_cvolume(volumes);
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_sink_mute(&mut self, name: &str, mute: bool) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_SINK_MUTE, tag);
        w.put_u32(INVALID_INDEX);
        w.put_string(Some(name));
        w.put_bool(mute);
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_source_volume(
        &mut self,
        name: &str,
        volumes: &[u32],
    ) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_SOURCE_VOLUME, tag);
        w.put_u32(INVALID_INDEX);
        w.put_string(Some(name));
        w.put_cvolume(volumes);
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_source_mute(&mut self, name: &str, mute: bool) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_SOURCE_MUTE, tag);
        w.put_u32(INVALID_INDEX);
        w.put_string(Some(name));
        w.put_bool(mute);
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_sink_input_volume(
        &mut self,
        index: u32,
        volumes: &[u32],
    ) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_SINK_INPUT_VOLUME, tag);
        w.put_u32(index);
        w.put_cvolume(volumes);
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_sink_input_mute(&mut self, index: u32, mute: bool) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_SINK_INPUT_MUTE, tag);
        w.put_u32(index);
        w.put_bool(mute);
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_default_sink(&mut self, name: &str) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_DEFAULT_SINK, tag);
        w.put_string(Some(name));
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_default_source(&mut self, name: &str) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_DEFAULT_SOURCE, tag);
        w.put_string(Some(name));
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_card_profile(&mut self, card: &str, profile: &str) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_CARD_PROFILE, tag);
        w.put_u32(INVALID_INDEX);
        w.put_string(Some(card));
        w.put_string(Some(profile));
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_sink_port(&mut self, sink: &str, port: &str) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_SINK_PORT, tag);
        w.put_u32(INVALID_INDEX);
        w.put_string(Some(sink));
        w.put_string(Some(port));
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    pub(crate) async fn set_source_port(&mut self, source: &str, port: &str) -> io::Result<()> {
        let tag = self.alloc_tag();
        let mut w = TagWriter::command(CMD_SET_SOURCE_PORT, tag);
        w.put_u32(INVALID_INDEX);
        w.put_string(Some(source));
        w.put_string(Some(port));
        let _ = self.send_and_wait(tag, w.into_bytes()).await?;
        Ok(())
    }

    /// Open a dedicated mono `s16le` record stream on the default source for
    /// microphone level metering (replaces spawning `parec`).
    pub(crate) async fn start_record_stream(
        socket: &Path,
        rate: u32,
        fragsize: u32,
        app_id: &str,
    ) -> io::Result<RecordStream> {
        let mut client = Self::connect(socket).await?;
        let tag = client.alloc_tag();
        let mut w = TagWriter::command(CMD_CREATE_RECORD_STREAM, tag);
        // PA_SAMPLE_S16LE = 3, 1 channel, `rate` Hz.
        w.put_sample_spec(3, 1, rate);
        // PA_CHANNEL_POSITION_MONO = 0.
        w.put_channel_map(&[0]);
        // Untargeted default source.
        w.put_u32(INVALID_INDEX);
        w.put_string(None);
        // maxlength, corked, fragsize.
        w.put_u32(u32::MAX);
        w.put_bool(false);
        w.put_u32(fragsize);
        // Flags (version >= 12).
        w.put_bool(false); // no_remap
        w.put_bool(false); // no_remix
        w.put_bool(false); // fix_format
        w.put_bool(false); // fix_rate
        w.put_bool(false); // fix_channels
        w.put_bool(false); // no_move
        w.put_bool(false); // variable_rate
        if client.version >= 13 {
            w.put_bool(false); // peak_detect
            w.put_bool(true); // adjust_latency
            w.put_proplist(&[
                ("application.name", "Triton"),
                ("application.id", app_id),
                ("media.role", "Production"),
            ]);
        }
        if client.version >= 14 {
            w.put_u32(INVALID_INDEX); // direct_on_input
        }
        if client.version >= 15 {
            w.put_bool(false); // early_requests
        }
        if client.version >= 17 {
            w.put_bool(false); // dont_inhibit_auto_suspend
            w.put_bool(false); // fail_on_suspend
        }
        if client.version >= 22 {
            w.put_u8(0); // n_formats (use sample_spec)
            w.put_cvolume(&[VOLUME_NORM]);
            w.put_bool(false); // muted
            w.put_bool(false); // volume_set
            w.put_bool(false); // muted_set
            w.put_bool(false); // muted_is_set / relative_volume
            w.put_bool(false); // passthrough
        }
        let reply = client.send_and_wait(tag, w.into_bytes()).await?;
        let mut r = TagReader::new(&reply);
        let channel = r.get_u32()?;
        Ok(RecordStream {
            stream: client.stream,
            reader: client.reader,
            channel,
        })
    }
}

/// Live PCM capture stream over a dedicated PulseAudio socket connection.
/// Dropping closes the socket and ends the capture stream immediately.
pub(crate) struct RecordStream {
    stream: UnixStream,
    reader: FrameReader,
    channel: u32,
}

impl RecordStream {
    /// Read the next PCM chunk. Cancel-safe for `tokio::select!`.
    pub(crate) async fn next_samples(&mut self) -> io::Result<Vec<u8>> {
        loop {
            let (channel, frame) = self.reader.read_frame(&mut self.stream).await?;
            if channel == self.channel {
                return Ok(frame);
            }
        }
    }
}

// ── Reply parsers ────────────────────────────────────────────────────────────

fn parse_device_list(reply: &[u8], version: u32, is_source: bool) -> io::Result<Vec<DeviceInfo>> {
    let mut r = TagReader::new(reply);
    let mut out = Vec::new();
    while !r.is_empty() {
        let index = r.get_u32()?;
        let name = r.get_string()?.unwrap_or_default();
        let description = r.get_string()?.unwrap_or_default();
        r.skip_sample_spec()?;
        let channel_map = r.get_channel_map()?;
        let _owner_module = r.get_u32()?;
        let volumes = r.get_cvolume()?;
        let mute = r.get_bool()?;
        let _monitor_idx = r.get_u32()?;
        let _monitor_name = r.get_string()?;
        let _latency = r.get_usec()?;
        let _driver = r.get_string()?;
        let _flags = r.get_u32()?;
        let properties = if version >= 13 {
            let p = r.get_proplist()?;
            let _configured_latency = r.get_usec()?;
            p
        } else {
            BTreeMap::new()
        };
        if version >= 15 {
            let _base_volume = r.get_volume()?;
            let _state = r.get_u32()?;
            let _n_volume_steps = r.get_u32()?;
            let _card = r.get_u32()?;
        }
        let mut ports = Vec::new();
        let mut active_port = None;
        if version >= 16 {
            let n_ports = r.get_u32()?;
            for _ in 0..n_ports {
                let port_name = r.get_string()?.unwrap_or_default();
                let port_desc = r.get_string()?.unwrap_or_default();
                let _priority = r.get_u32()?;
                let available = if version >= 24 {
                    let avail = r.get_u32()?;
                    if version >= 34 {
                        let _availability_group = r.get_string()?;
                        let _port_type = r.get_u32()?;
                    }
                    avail
                } else {
                    0
                };
                ports.push(PortInfo {
                    name: port_name,
                    description: port_desc,
                    available,
                });
            }
            active_port = r.get_string()?;
        }
        let format_version = if is_source { 22 } else { 21 };
        if version >= format_version {
            let n_formats = r.get_u8()?;
            for _ in 0..n_formats {
                r.skip_format_info()?;
            }
        }
        out.push(DeviceInfo {
            index,
            name,
            description,
            channel_map,
            volumes,
            mute,
            properties,
            ports,
            active_port,
        });
    }
    Ok(out)
}

fn parse_sink_input_list(reply: &[u8], version: u32) -> io::Result<Vec<SinkInputInfo>> {
    let mut r = TagReader::new(reply);
    let mut out = Vec::new();
    while !r.is_empty() {
        let index = r.get_u32()?;
        let _name = r.get_string()?;
        let _owner_module = r.get_u32()?;
        let _client = r.get_u32()?;
        let _sink = r.get_u32()?;
        r.skip_sample_spec()?;
        let _channel_map = r.get_channel_map()?;
        let volumes = r.get_cvolume()?;
        let _buffer_usec = r.get_usec()?;
        let _sink_usec = r.get_usec()?;
        let _resample = r.get_string()?;
        let _driver = r.get_string()?;
        let mute = if version >= 11 { r.get_bool()? } else { false };
        let properties = if version >= 13 {
            r.get_proplist()?
        } else {
            BTreeMap::new()
        };
        if version >= 19 {
            let _corked = r.get_bool()?;
        }
        if version >= 20 {
            let _has_volume = r.get_bool()?;
            let _volume_writable = r.get_bool()?;
        }
        if version >= 21 {
            r.skip_format_info()?;
        }
        out.push(SinkInputInfo {
            index,
            volumes,
            mute,
            properties,
        });
    }
    Ok(out)
}

fn parse_source_output_list(reply: &[u8], version: u32) -> io::Result<Vec<SourceOutputInfo>> {
    let mut r = TagReader::new(reply);
    let mut out = Vec::new();
    while !r.is_empty() {
        let _index = r.get_u32()?;
        let _name = r.get_string()?;
        let _owner_module = r.get_u32()?;
        let _client = r.get_u32()?;
        let source = r.get_u32()?;
        r.skip_sample_spec()?;
        let _channel_map = r.get_channel_map()?;
        let _buffer_usec = r.get_usec()?;
        let _source_usec = r.get_usec()?;
        let _resample = r.get_string()?;
        let _driver = r.get_string()?;
        let properties = if version >= 13 {
            r.get_proplist()?
        } else {
            BTreeMap::new()
        };
        let corked = if version >= 19 { r.get_bool()? } else { false };
        if version >= 22 {
            let _volumes = r.get_cvolume()?;
            let _mute = r.get_bool()?;
            let _has_volume = r.get_bool()?;
            let _volume_writable = r.get_bool()?;
            r.skip_format_info()?;
        }
        out.push(SourceOutputInfo {
            source,
            corked,
            properties,
        });
    }
    Ok(out)
}

fn parse_card_list(reply: &[u8], version: u32) -> io::Result<Vec<CardInfo>> {
    let mut r = TagReader::new(reply);
    let mut out = Vec::new();
    while !r.is_empty() {
        let _index = r.get_u32()?;
        let name = r.get_string()?.unwrap_or_default();
        let _owner_module = r.get_u32()?;
        let _driver = r.get_string()?;
        let n_profiles = r.get_u32()?;
        let mut profiles = Vec::with_capacity(n_profiles as usize);
        for _ in 0..n_profiles {
            let p_name = r.get_string()?.unwrap_or_default();
            let p_desc = r.get_string()?.unwrap_or_default();
            let _n_sinks = r.get_u32()?;
            let _n_sources = r.get_u32()?;
            let _priority = r.get_u32()?;
            let available = if version >= 29 {
                r.get_u32()? != 0
            } else {
                true
            };
            profiles.push(CardProfileInfo {
                name: p_name,
                description: p_desc,
                available,
            });
        }
        let active_profile = r.get_string()?.unwrap_or_default();
        let properties = r.get_proplist()?;
        let mut ports = Vec::new();
        if version >= 26 {
            let n_ports = r.get_u32()?;
            for _ in 0..n_ports {
                let p_name = r.get_string()?.unwrap_or_default();
                let _p_desc = r.get_string()?;
                let _priority = r.get_u32()?;
                let available = r.get_u32()?;
                let direction = r.get_u8()?;
                let _port_props = r.get_proplist()?;
                let n_port_profiles = r.get_u32()?;
                for _ in 0..n_port_profiles {
                    let _ = r.get_string()?;
                }
                if version >= 27 {
                    let _latency_offset = r.get_s64()?;
                }
                let (availability_group, port_type) = if version >= 34 {
                    (r.get_string()?.unwrap_or_default(), r.get_u32()?)
                } else {
                    (String::new(), 0)
                };
                ports.push(CardPortInfo {
                    name: p_name,
                    available,
                    direction,
                    availability_group,
                    port_type,
                });
            }
        }
        out.push(CardInfo {
            name,
            properties,
            profiles,
            active_profile,
            ports,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tagstruct_round_trip() {
        let mut w = TagWriter::command(CMD_SET_SINK_VOLUME, 42);
        w.put_u32(INVALID_INDEX);
        w.put_string(Some("speakers"));
        w.put_string(None);
        w.put_bool(true);
        w.put_bool(false);
        w.put_channel_map(&[1, 2]);
        w.put_cvolume(&[32_768, 65_536]);
        w.put_proplist(&[("application.name", "Triton"), ("media.role", "Event")]);

        let bytes = w.into_bytes();
        let mut r = TagReader::new(&bytes);
        assert_eq!(r.get_u32().unwrap(), CMD_SET_SINK_VOLUME);
        assert_eq!(r.get_u32().unwrap(), 42);
        assert_eq!(r.get_u32().unwrap(), INVALID_INDEX);
        assert_eq!(r.get_string().unwrap().as_deref(), Some("speakers"));
        assert_eq!(r.get_string().unwrap(), None);
        assert!(r.get_bool().unwrap());
        assert!(!r.get_bool().unwrap());
        assert_eq!(r.get_channel_map().unwrap(), vec![1, 2]);
        assert_eq!(r.get_cvolume().unwrap(), vec![32_768, 65_536]);
        let props = r.get_proplist().unwrap();
        assert_eq!(
            props.get("application.name").map(String::as_str),
            Some("Triton")
        );
        assert_eq!(props.get("media.role").map(String::as_str), Some("Event"));
        assert!(r.is_empty());
    }

    #[tokio::test]
    #[ignore = "reads from the host's live PulseAudio/PipeWire socket"]
    async fn live_pipewire_pulse_round_trip() {
        let socket = default_socket().expect("pulse socket");
        let mut client = PulseClient::connect(&socket).await.expect("connect");
        client
            .subscribe(SUB_MASK_ALL_AUDIO)
            .await
            .expect("subscribe");
        let server = client.get_server_info().await.expect("server info");
        let sinks = client.get_sinks().await.expect("sinks");
        let sources = client.get_sources().await.expect("sources");
        let inputs = client.get_sink_inputs().await.expect("sink inputs");
        let outputs = client.get_source_outputs().await.expect("source outputs");
        let cards = client.get_cards().await.expect("cards");
        assert!(!server.default_sink.is_empty(), "default sink");
        assert!(!sinks.is_empty(), "at least one sink");
        assert!(!sources.is_empty(), "at least one source");
        assert!(!cards.is_empty(), "at least one card");
        let _ = (inputs, outputs);
    }
}
