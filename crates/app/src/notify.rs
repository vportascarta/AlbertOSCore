//! Signes de vie envoyés à systemd (protocole `sd_notify`).
//!
//! Sans systemd, rien n'est envoyé.

use std::os::linux::net::SocketAddrExt;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};

use albertos_i18n::tr;

/// L'interface est prête.
pub const READY: &str = "READY=1";
/// L'interface répond encore.
pub const ALIVE: &str = "WATCHDOG=1";

/// Liaison avec systemd, s'il attend des nouvelles.
#[derive(Debug, Default)]
pub struct Notifier {
    socket: Option<UnixDatagram>,
}

impl Notifier {
    /// Ouvre la socket indiquée par `NOTIFY_SOCKET`.
    #[must_use]
    pub fn from_env() -> Self {
        let socket = std::env::var_os("NOTIFY_SOCKET").and_then(|path| {
            let bytes = path.as_bytes();
            let address = match bytes.strip_prefix(b"@") {
                Some(name) => SocketAddr::from_abstract_name(name),
                None => SocketAddr::from_pathname(&path),
            };
            let socket = UnixDatagram::unbound().ok()?;
            socket.connect_addr(&address.ok()?).ok()?;
            // Le fil d'affichage ne doit jamais attendre systemd.
            socket.set_nonblocking(true).ok()?;
            Some(socket)
        });
        Self { socket }
    }

    /// Envoie un état, par exemple [`ALIVE`].
    pub fn send(&self, state: &str) {
        if let Some(socket) = &self.socket
            && let Err(error) = socket.send(state.as_bytes())
        {
            tracing::warn!(%error, "{}", tr!("systemd ne reçoit pas les signes de vie"));
        }
    }
}
