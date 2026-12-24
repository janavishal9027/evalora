//! One window per person. A second start of the program hands its link to the
//! first through a named pipe, which only the same Windows user can write to.

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(3);
const LONGEST_LINK: u64 = 8 * 1024;

/// The right to be the only window, held until the program ends.
#[derive(Clone)]
pub struct Instance {
    name: String,
    pipe: Arc<Mutex<Option<NamedPipeServer>>>,
}

impl Instance {
    /// Fails with the name of the pipe when another window has it.
    pub fn claim(folder: &Path) -> Result<Self, String> {
        let name = format!(r"\\.\pipe\{}", folder.to_string_lossy().replace(['\\', '/', ':'], "-"));
        match ServerOptions::new().first_pipe_instance(true).create(&name) {
            Ok(pipe) => Ok(Self { name, pipe: Arc::new(Mutex::new(Some(pipe))) }),
            Err(_) => Err(name),
        }
    }

    /// The links of later starts. Empty when the program was started without one.
    pub fn listen(&self) -> Option<UnboundedReceiver<String>> {
        let mut pipe = self.pipe.lock().unwrap_or_else(PoisonError::into_inner).take()?;
        let name = self.name.clone();
        let (sender, receiver) = unbounded_channel();
        tokio::spawn(async move {
            loop {
                let connected = pipe.connect().await;
                // The next start needs a waiting pipe before this one closes.
                let Ok(next) = ServerOptions::new().create(&name) else { return };
                let mut caller = std::mem::replace(&mut pipe, next).take(LONGEST_LINK);
                if connected.is_err() {
                    continue;
                }
                let mut link = String::new();
                // Ends with an error when the caller has already gone, which loses nothing.
                let _ = timeout(PATIENCE, caller.read_to_string(&mut link)).await;
                if sender.send(link).is_err() {
                    return;
                }
            }
        });
        Some(receiver)
    }
}

/// Gives the link to the window that is already open.
pub async fn hand_over(name: &str, link: &str) -> io::Result<()> {
    let mut pipe = ClientOptions::new().open(name)?;
    pipe.write_all(link.as_bytes()).await?;
    pipe.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn later_starts_reach_the_first() {
        let folder = std::env::temp_dir().join(format!("evalora-instance-{}", std::process::id()));
        let first = Instance::claim(&folder).ok().unwrap();
        let mut links = first.listen().unwrap();
        let name = Instance::claim(&folder).err().unwrap();
        for link in ["evalora://open?link=a", "", "evalora://open?link=b"] {
            hand_over(&name, link).await.unwrap();
            assert_eq!(timeout(PATIENCE, links.recv()).await.unwrap().unwrap(), link);
        }
    }
}
