//! logind's auto path also covers applications started by the user manager.
use std::collections::HashMap;
use zbus::{zvariant::OwnedValue, Connection};

pub async fn desktop_active() -> Option<bool> {
    let bus = Connection::system().await.ok()?;
    let reply = bus
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &("org.freedesktop.login1.Session",),
        )
        .await
        .ok()?;
    let mut props: HashMap<String, OwnedValue> = reply.body().deserialize().ok()?;
    let active = bool::try_from(props.remove("Active")?).ok()?;
    let locked = bool::try_from(props.remove("LockedHint")?).ok()?;
    Some(active && !locked)
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    #[ignore = "requires an active unlocked logind session"]
    async fn detects_live_desktop() {
        assert_eq!(super::desktop_active().await, Some(true));
    }
}
