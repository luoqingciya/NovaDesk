//! logind's auto path also covers applications started by the user manager.
//! Falls back to `XDG_SESSION_ID` and `user/self.Display` when `/session/auto`
//! is unavailable, and caches the system D-Bus connection across polls.
use std::collections::HashMap;
use tokio::sync::Mutex;
use zbus::{
    zvariant::{OwnedObjectPath, OwnedValue},
    Connection,
};

static SYSTEM_BUS: Mutex<Option<Connection>> = Mutex::const_new(None);

async fn system_bus() -> Option<Connection> {
    let mut guard = SYSTEM_BUS.lock().await;
    if let Some(conn) = guard.as_ref() {
        return Some(conn.clone());
    }
    let conn = Connection::system().await.ok()?;
    *guard = Some(conn.clone());
    Some(conn)
}

async fn invalidate_bus(bad: &Connection) {
    let mut guard = SYSTEM_BUS.lock().await;
    if guard
        .as_ref()
        .is_some_and(|c| c.unique_name() == bad.unique_name())
    {
        *guard = None;
    }
}

async fn probe_session_path(bus: &Connection, path: &str) -> Result<Option<bool>, zbus::Error> {
    let reply = bus
        .call_method(
            Some("org.freedesktop.login1"),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &("org.freedesktop.login1.Session",),
        )
        .await?;
    let Ok(mut props) = reply.body().deserialize::<HashMap<String, OwnedValue>>() else {
        return Ok(None);
    };
    let (Some(active_v), Some(locked_v)) = (props.remove("Active"), props.remove("LockedHint"))
    else {
        return Ok(None);
    };
    let (Ok(active), Ok(locked)) = (bool::try_from(active_v), bool::try_from(locked_v)) else {
        return Ok(None);
    };
    Ok(Some(active && !locked))
}

async fn probe_with_fallbacks(bus: &Connection) -> Result<Option<bool>, zbus::Error> {
    match probe_session_path(bus, "/org/freedesktop/login1/session/auto").await {
        Ok(Some(val)) => return Ok(Some(val)),
        Ok(None) => {}
        Err(err) if matches!(err, zbus::Error::InputOutput(_)) => {
            return Err(err);
        }
        Err(_) => {}
    }

    if let Some(session_id) = std::env::var("XDG_SESSION_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        match bus
            .call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                "GetSession",
                &(session_id,),
            )
            .await
        {
            Ok(reply) => {
                if let Ok(path) = reply.body().deserialize::<OwnedObjectPath>() {
                    match probe_session_path(bus, path.as_str()).await {
                        Ok(Some(val)) => return Ok(Some(val)),
                        Ok(None) => {}
                        Err(err) if matches!(err, zbus::Error::InputOutput(_)) => return Err(err),
                        Err(_) => {}
                    }
                }
            }
            Err(err) if matches!(err, zbus::Error::InputOutput(_)) => return Err(err),
            Err(_) => {}
        }
    }

    match bus
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/user/self",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.User", "Display"),
        )
        .await
    {
        Ok(reply) => {
            if let Ok(val) = reply.body().deserialize::<OwnedValue>() {
                if let Ok((_id, path)) = <(String, OwnedObjectPath)>::try_from(val) {
                    let p = path.as_str();
                    if !p.is_empty() && p != "/" {
                        match probe_session_path(bus, p).await {
                            Ok(Some(active)) => return Ok(Some(active)),
                            Ok(None) => {}
                            Err(err) if matches!(err, zbus::Error::InputOutput(_)) => {
                                return Err(err)
                            }
                            Err(_) => {}
                        }
                    }
                }
            }
        }
        Err(err) if matches!(err, zbus::Error::InputOutput(_)) => return Err(err),
        Err(_) => {}
    }

    Ok(None)
}

pub async fn desktop_active() -> Option<bool> {
    for _ in 0..2 {
        let bus = system_bus().await?;
        match probe_with_fallbacks(&bus).await {
            Ok(result) => return result,
            Err(_) => {
                invalidate_bus(&bus).await;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    #[ignore = "requires an active unlocked logind session"]
    async fn detects_live_desktop() {
        assert_eq!(super::desktop_active().await, Some(true));
    }
}
