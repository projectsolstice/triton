//! A single application bus connection owns the name, notification actions
//! and suspend request. Dropping the last handle releases the connection.
use std::{collections::HashMap, sync::Arc};
use tokio::sync::mpsc;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Proxy, Variant};
const BUS: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const APP: &str = "org.freedesktop.Application";
const NOTIFY: &str = "org.freedesktop.portal.Notification";

#[derive(Debug, Clone)]
pub enum DesktopEvent {
    Activate {
        token: Option<String>,
        uris: Vec<String>,
        action: Option<String>,
        parameters: Vec<OwnedVariant>,
    },
    Background(Result<bool, String>),
    Inhibited(Result<bool, String>),
    NotificationError(String),
}
type Sink = Arc<dyn Fn(DesktopEvent) + Send + Sync>;
struct Application(Sink);
type Data = HashMap<String, OwnedVariant>;
fn token(data: Data) -> Option<String> {
    data.get("activation-token")
        .and_then(|s| String::try_from(s.clone()).ok())
        .filter(|s| !s.is_empty() && !s.contains('\0'))
}
#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, data: Data) {
        self.open(Vec::new(), data);
    }
    fn open(&self, uris: Vec<String>, data: Data) {
        (self.0)(DesktopEvent::Activate {
            token: token(data),
            uris,
            action: None,
            parameters: vec![],
        });
    }
    fn activate_action(&self, action: &str, parameters: Vec<OwnedVariant>, data: Data) {
        (self.0)(DesktopEvent::Activate {
            token: token(data),
            uris: vec![],
            action: Some(action.into()),
            parameters,
        });
    }
}

#[derive(Debug, Default)]
pub struct Notification {
    pub title: String,
    pub body: String,
    /// Percent complete. Reuse the same notification ID for updates.
    pub progress: Option<u8>,
    /// Application action name without the app. prefix.
    pub default_action: Option<String>,
    /// Label and application action name.
    pub buttons: Vec<(String, String)>,
}
impl Notification {
    fn fields(self) -> HashMap<&'static str, Variant<'static>> {
        let mut fields = HashMap::from([
            ("title", Variant::from(self.title)),
            (
                "body",
                Variant::from(match self.progress {
                    Some(p) if self.body.is_empty() => format!("{}%", p.min(100)),
                    Some(p) => format!("{}%  {}", p.min(100), self.body),
                    None => self.body,
                }),
            ),
        ]);
        if let Some(action) = self.default_action {
            fields.insert("default-action", Variant::from(format!("app.{action}")));
        }
        if !self.buttons.is_empty() {
            let buttons = self
                .buttons
                .into_iter()
                .map(|(label, action)| {
                    HashMap::from([
                        ("label", Variant::from(label)),
                        ("action", Variant::from(format!("app.{action}"))),
                    ])
                })
                .collect::<Vec<_>>();
            fields.insert("buttons", Variant::from(buttons));
        }
        fields
    }
}
enum Command {
    Notify(String, Option<Notification>),
    Background(String, String),
    Suspend(String, Option<String>),
}
#[derive(Debug, Clone)]
pub struct DesktopServices(mpsc::UnboundedSender<Command>);
impl DesktopServices {
    /// Register before creating any windows. None means the existing primary
    /// accepted the activation. A missing bus is an error the caller can handle.
    pub fn register<E: Send + 'static>(
        id: &str,
        tx: crate::EventSender<E>,
        map: fn(DesktopEvent) -> E,
    ) -> Result<Option<Self>, String> {
        let id = id.to_owned();
        let (ready, result) = std::sync::mpsc::sync_channel(1);
        let (commands, rx) = mpsc::unbounded_channel();
        let sink: Sink = Arc::new(move |ev| {
            let _ = tx.send(map(ev));
        });
        std::thread::Builder::new()
            .name("desktop-services".into())
            .spawn(move || {
                let run = || -> Result<(), String> {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| e.to_string())?;
                    rt.block_on(async {
                        let Some(conn) =
                            claim(&id, sink.clone()).await.map_err(|e| e.to_string())?
                        else {
                            let _ = ready.send(Ok(false));
                            return Ok(());
                        };
                        let _ = ready.send(Ok(true));
                        serve(conn, rx, sink).await;
                        Ok(())
                    })
                };
                if let Err(e) = run() {
                    let _ = ready.send(Err(e));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(result
            .recv()
            .map_err(|e| e.to_string())??
            .then_some(Self(commands)))
    }
    pub fn notify(&self, id: impl Into<String>, notification: Notification) {
        let _ = self.0.send(Command::Notify(id.into(), Some(notification)));
    }
    pub fn withdraw(&self, id: impl Into<String>) {
        let _ = self.0.send(Command::Notify(id.into(), None));
    }
    pub fn request_background(&self, parent: &str, reason: &str) {
        let _ = self
            .0
            .send(Command::Background(parent.into(), reason.into()));
    }
    /// Pass None to release the current suspend request. Does not inhibit screen locking.
    pub fn inhibit_suspend(&self, parent: &str, reason: Option<&str>) {
        let _ = self
            .0
            .send(Command::Suspend(parent.into(), reason.map(str::to_owned)));
    }
}

async fn claim(id: &str, sink: Sink) -> zbus::Result<Option<Connection>> {
    let path = format!("/{}", id.replace('.', "/").replace('-', "_"));
    let conn = zbus::connection::Builder::session()
        .serve_at(path.as_str(), Application(sink))
        .build()
        .await?;
    match conn
        .request_name_with_flags(id, zbus::fdo::RequestNameFlags::DO_NOT_QUEUE)
        .await
    {
        Ok(_) => Ok(Some(conn)),
        Err(zbus::Error::NameTaken) => {
            let proxy = Proxy::new(&conn, id, path.as_str(), APP).await?;
            let mut data = HashMap::new();
            if let Ok(t) = std::env::var("XDG_ACTIVATION_TOKEN") {
                data.insert("activation-token", Variant::from(t));
            }
            proxy.call::<_, _, ()>("Activate", &(data,)).await?;
            Ok(None)
        }
        Err(e) => Err(e),
    }
}
async fn background(conn: Connection, parent: String, reason: String) -> Result<bool, String> {
    let result = crate::portal::request_result(conn, move |c, token| async move {
        let opts = HashMap::from([
            ("handle_token", Variant::from(token)),
            ("reason", Variant::from(reason)),
        ]);
        async {
            Proxy::new(&c, BUS, PATH, "org.freedesktop.portal.Background")
                .await?
                .call::<_, _, OwnedObjectPath>("RequestBackground", &(parent, opts))
                .await
        }
        .await
        .map_err(|e| crate::PortalError::Dbus(e.to_string()))
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(result
        .get("background")
        .and_then(|v| bool::try_from(v.clone()).ok())
        .unwrap_or(false))
}
async fn suspend(
    c: &Connection,
    current: &mut Option<OwnedObjectPath>,
    parent: String,
    reason: Option<String>,
) -> zbus::Result<bool> {
    if let Some(path) = current.as_ref() {
        let result = Proxy::new(c, BUS, path.as_str(), "org.freedesktop.portal.Request")
            .await?
            .call::<_, _, ()>("Close", &())
            .await;
        // A restarted portal no longer owns the request. Preserve the handle
        // for retry on transport errors while accepting an already gone guard.
        match result {
            Ok(()) => {}
            Err(zbus::Error::FDO(error))
                if matches!(
                    *error,
                    zbus::fdo::Error::UnknownObject(_) | zbus::fdo::Error::UnknownMethod(_)
                ) => {}
            Err(error) => return Err(error),
        }
        *current = None;
    }
    if let Some(reason) = reason {
        let opts = HashMap::from([("reason", Variant::from(reason))]);
        *current = Some(
            Proxy::new(c, BUS, PATH, "org.freedesktop.portal.Inhibit")
                .await?
                .call("Inhibit", &(parent, 4u32, opts))
                .await?,
        );
    }
    Ok(current.is_some())
}
async fn serve(c: Connection, mut rx: mpsc::UnboundedReceiver<Command>, sink: Sink) {
    let mut current = None;
    while let Some(cmd) = rx.recv().await {
        match cmd {
            Command::Notify(id, n) => {
                let result = async {
                    let proxy = Proxy::new(&c, BUS, PATH, NOTIFY).await?;
                    match n {
                        Some(n) => {
                            proxy
                                .call::<_, _, ()>("AddNotification", &(id, n.fields()))
                                .await
                        }
                        None => proxy.call::<_, _, ()>("RemoveNotification", &(id,)).await,
                    }
                }
                .await;
                if let Err(e) = result {
                    sink(DesktopEvent::NotificationError(e.to_string()));
                }
            }
            Command::Background(parent, reason) => {
                let sink = sink.clone();
                let conn = c.clone();
                tokio::spawn(async move {
                    sink(DesktopEvent::Background(
                        background(conn, parent, reason).await,
                    ));
                });
            }
            Command::Suspend(parent, reason) => sink(DesktopEvent::Inhibited(
                suspend(&c, &mut current, parent, reason)
                    .await
                    .map_err(|e| e.to_string()),
            )),
        }
    }
    if current.is_some() {
        let _ = suspend(&c, &mut current, String::new(), None).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_progress_and_actions() {
        let fields = Notification {
            progress: Some(140),
            body: "Copying".into(),
            default_action: Some("show".into()),
            buttons: vec![("Cancel".into(), "cancel".into())],
            ..Default::default()
        }
        .fields();
        assert_eq!(<&str>::try_from(&fields["body"]).unwrap(), "100%  Copying");
        assert_eq!(
            <&str>::try_from(&fields["default-action"]).unwrap(),
            "app.show"
        );
        assert_eq!(fields["buttons"].value_signature().to_string(), "aa{sv}");
    }

    #[test]
    #[ignore = "requires a private session bus with a test portal"]
    fn private_services_roundtrip() {
        assert_eq!(std::env::var("TRITON_TEST_BUS").as_deref(), Ok("private"));
        let (tx, rx) = crate::event_channel();
        let id = "org.example.TritonTest";
        let primary = DesktopServices::register(id, tx.clone(), std::convert::identity)
            .unwrap()
            .unwrap();
        assert!(
            DesktopServices::register(id, tx, std::convert::identity)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            rx.try_recv(),
            Some(DesktopEvent::Activate { action: None, .. })
        ));
        primary.notify(
            "task",
            Notification {
                title: "Test".into(),
                progress: Some(40),
                buttons: vec![("Show".into(), "show".into())],
                ..Default::default()
            },
        );
        primary.withdraw("task");
        primary.inhibit_suspend("", Some("Expired"));
        primary.inhibit_suspend("", None);
        primary.inhibit_suspend("", Some("Test"));
        primary.inhibit_suspend("", None);
        primary.request_background("", "deny");
        primary.request_background("", "allow");
        let mut seen = vec![];
        let mut loop_ = smithay_client_toolkit::reexports::calloop::EventLoop::try_new().unwrap();
        loop_
            .handle()
            .insert_source(rx.rx, |event, (), out: &mut Vec<DesktopEvent>| {
                if let smithay_client_toolkit::reexports::calloop::channel::Event::Msg(msg) = event
                {
                    out.push(msg);
                }
            })
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while seen.len() < 7 && std::time::Instant::now() < deadline {
            loop_
                .dispatch(
                    Some(deadline.saturating_duration_since(std::time::Instant::now())),
                    &mut seen,
                )
                .unwrap();
        }
        eprintln!("{seen:?}");
        assert_eq!(
            seen.iter()
                .filter_map(|e| match e {
                    DesktopEvent::Inhibited(Ok(active)) => Some(*active),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [true, false, true, false]
        );
        for flag in [true, false] {
            assert!(
                seen.iter()
                    .any(|e| matches!(e,DesktopEvent::Inhibited(Ok(v)) if *v==flag))
            );
            assert!(
                seen.iter()
                    .any(|e| matches!(e,DesktopEvent::Background(Ok(v)) if *v==flag))
            );
        }
        assert!(seen.iter().any(|e|matches!(e,DesktopEvent::Activate{action:Some(a),token:Some(t),..} if a=="show"&&t=="test-token")));
    }
}
