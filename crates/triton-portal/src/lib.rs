//! Submit XDG OpenURI requests on the caller's bus connection. The caller
//! chooses whether to subscribe to the returned request's Response signal.
#![forbid(unsafe_code)]

use std::{collections::HashMap, fs::File};
use zbus::{Connection, Fd, OwnedObjectPath, Proxy, Variant};

pub enum Target<'a> {
    Uri(&'a str),
    File(&'a File),
    /// Show this item in its containing directory.
    Reveal(&'a File),
}

pub async fn open(
    conn: &Connection,
    target: Target<'_>,
    parent: &str,
    options: HashMap<&str, Variant<'_>>,
) -> zbus::Result<OwnedObjectPath> {
    let proxy = Proxy::new(
        conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.OpenURI",
    )
    .await?;
    match target {
        Target::Uri(uri) => proxy.call("OpenURI", &(parent, uri, options)).await,
        Target::File(file) => {
            proxy
                .call("OpenFile", &(parent, Fd::from(file), options))
                .await
        }
        Target::Reveal(file) => {
            proxy
                .call("OpenDirectory", &(parent, Fd::from(file), options))
                .await
        }
    }
}
