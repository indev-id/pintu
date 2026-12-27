//! Stands between a person and sshd, and writes down what happens there. The agent signs in to sshd itself, so the person
//! has no way around it, and nothing they do in their account can switch it off.

use super::config::Guarded;
use super::sftp::Sftp;
use super::ssh::{self, Visitor};
use super::tape::{About, Kind, Shelf, Side, Tape};
use anyhow::{bail, ensure, Context, Result};
use parking_lot::Mutex;
use pintu_core::proto::Start;
use russh::keys::{Certificate, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::server::{self, Auth, ChannelOpenHandle, PublicKeyOffer, Session, VerifiedPublicKey};
use russh::{client, Channel, ChannelId, ChannelMsg, ChannelOpenFailure, ChannelReadHalf, ChannelWriteHalf, MethodKind, MethodSet, Pty, Sig, SshId};
use ssh_key::private::Ed25519Keypair;
use ssh_key::{PrivateKey, PublicKey};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

/// As many windows on one connection as sshd allows.
const CHANNELS: usize = 10;
const PATIENCE: Duration = Duration::from_secs(15);

/// Looks whether sshd would let the agent in, before anyone is told that they can come. Gives the key to know the agent by.
pub async fn ready(r: &Guarded, s: &Start, state: &Path) -> Result<String> {
    PublicKey::from_openssh(&s.ssh_key).context("ssh needs a key, so use: pintu ssh")?;
    enter(r, &Visitor::new(s), s.access, state).await?;
    Ok(ssh::own_host_key(state)?.public_key().to_openssh()?)
}

/// Asks a server for its host key, without signing in.
pub async fn meet(r: &Guarded) -> Result<String> {
    struct Look(Arc<Mutex<Option<PublicKey>>>);
    impl client::Handler for Look {
        type Error = anyhow::Error;
        async fn check_server_key(&mut self, shown: &PublicKeyOrCertificate) -> Result<bool> {
            if let PublicKeyOrCertificate::PublicKey { key, .. } = shown {
                *self.0.lock() = Some(key.clone());
            }
            Ok(false)
        }
    }
    let seen = Arc::new(Mutex::new(None));
    let _ = tokio::time::timeout(PATIENCE, client::connect_stream(Arc::new(settings()), super::guard::dial(r).await?, Look(seen.clone()))).await;
    let key = seen.lock().take().with_context(|| format!("{} doesn't show an ed25519 host key, and without one it can't be recorded", r.name))?;
    Ok(PublicKey::from(key.key_data().clone()).to_openssh()?)
}

/// The agent's own connection to sshd.
pub struct Inside {
    ssh: client::Handle<Known>,
    _cut: Cut,
}

/// When this goes, the connection to sshd goes, whatever else still holds on to it.
struct Cut(std::net::TcpStream);

impl Drop for Cut {
    fn drop(&mut self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

/// Which host keys sshd may show.
struct Known(Vec<PublicKey>);

impl client::Handler for Known {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, shown: &PublicKeyOrCertificate) -> Result<bool> {
        Ok(matches!(shown, PublicKeyOrCertificate::PublicKey { key, .. } if self.0.iter().any(|k| k.key_data() == key.key_data())))
    }
}

/// Signs in to sshd for this person, with a key that nobody else ever sees.
pub async fn enter(r: &Guarded, who: &Visitor, access: i64, state: &Path) -> Result<Inside> {
    let known: Vec<PublicKey> = ssh::host_keys(r).iter().filter_map(|k| PublicKey::from_openssh(k).ok()).filter(|k| k.algorithm() == ssh_key::Algorithm::Ed25519).collect();
    ensure!(!known.is_empty(), "to record, the agent needs the ed25519 host key of {}. Set host_keys to the line that this prints: ssh-keyscan -t ed25519 {}", r.name, r.address()?.rsplit_once(':').map_or("", |(h, _)| h));
    let tcp = super::guard::dial(r).await?;
    let source = match r.source_address.as_str() {
        "" => tcp.local_addr()?.ip().to_canonical().to_string(),
        other => other.to_string(),
    };
    let tcp = tcp.into_std()?;
    let cut = Cut(tcp.try_clone()?);
    let key = PrivateKey::from(Ed25519Keypair::from_seed(&pintu_core::random_bytes()));
    let mine = Visitor { ssh_key: key.public_key().to_openssh()?, ..who.clone() };
    // sshd only looks at the time when someone signs in, and that is now.
    let certificate = ssh::sign(state, &mine, access, &source, pintu_core::now_ms() + 5 * 60_000)?;
    let signed_in = async {
        let mut ssh = client::connect_stream(Arc::new(settings()), TcpStream::from_std(tcp)?, Known(known)).await.with_context(|| format!("{} didn't show the host key that the agent knows", r.name))?;
        let done = ssh.authenticate_openssh_cert(&who.level, PrivateKeyWithHashAlg::new(Arc::new(key), None), certificate).await?;
        ensure!(done.success(), "{} doesn't let the agent in as {}. Does that user exist there, and does its sshd trust this agent? See: pintu agent trust-ssh", r.name, who.level);
        anyhow::Ok(ssh)
    };
    let ssh = tokio::time::timeout(PATIENCE, signed_in).await.with_context(|| format!("signing in to {} took too long", r.name))??;
    Ok(Inside { ssh, _cut: cut })
}

fn settings() -> client::Config {
    let mut c = client::Config::default();
    c.client_id = name();
    c.preferred.key = Cow::Borrowed(&[ssh_key::Algorithm::Ed25519]);
    c.max_channels = CHANNELS;
    c
}

fn name() -> SshId {
    SshId::Standard(Cow::Borrowed("SSH-2.0-pintu"))
}

/// Carries everything between the person and sshd until one of them is done. When this is dropped, all of it ends.
pub async fn run<S>(person: S, inside: Inside, resource: &str, who: Visitor, access: i64, state: &Path, shelf: Arc<Shelf>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut config = server::Config::default();
    config.server_id = name();
    config.methods = MethodSet::from(&[MethodKind::PublicKey][..]);
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    config.max_auth_attempts = 6;
    config.keys = vec![ssh::own_host_key(state)?];
    config.max_channels = CHANNELS;
    // Only a full queue of requests would keep the output of others waiting.
    config.channel_buffer_size = 4096;
    // How long someone may do nothing is not for the agent to say.
    config.inactivity_timeout = None;
    let (known, is_known) = oneshot::channel();
    let (rooms, mut new_rooms) = mpsc::unbounded_channel();
    let key = PublicKey::from_openssh(&who.ssh_key)?;
    let Inside { ssh, _cut } = inside;
    let door = Door { who, key, access, resource: resource.into(), shelf, ssh, known: Some(known), rooms, open: Default::default() };
    let (_, session) = tokio::time::timeout(PATIENCE, server::start_stream(Arc::new(config), person, door)).await.context("nobody said hello")??;
    tokio::pin!(session);
    let mut busy = JoinSet::new();
    let late = async {
        if let Ok(Ok(())) = tokio::time::timeout(Duration::from_secs(60), is_known).await {
            std::future::pending().await
        }
    };
    tokio::pin!(late);
    loop {
        tokio::select! {
            over = &mut session => {
                if let Err(e) = over {
                    tracing::debug!("access {access}: {e:#}");
                }
                return Ok(());
            }
            Some(room) = new_rooms.recv() => { busy.spawn(Room::carry(room)); }
            Some(done) = busy.join_next() => done??,
            _ = &mut late => bail!("nobody signed in"),
        }
    }
}

type Writing = Arc<Mutex<Option<Paper>>>;

/// The recording of one window, and how to read what goes through it.
struct Paper {
    tape: Tape,
    sftp: Option<Sftp>,
}

impl Paper {
    fn sent(&mut self, data: &[u8]) -> Result<()> {
        if let Some(s) = &mut self.sftp {
            for line in s.asks(data)? {
                self.tape.note(&line)?;
            }
        }
        self.tape.sent(data)
    }
    fn shown(&mut self, from: Side, data: &[u8]) -> Result<()> {
        if let (Some(s), Side::Out) = (&mut self.sftp, from) {
            for line in s.answers(data)? {
                self.tape.note(&line)?;
            }
        }
        self.tape.shown(from, data)
    }
}

/// The side that the person talks to.
struct Door {
    who: Visitor,
    key: PublicKey,
    access: i64,
    resource: String,
    shelf: Arc<Shelf>,
    ssh: client::Handle<Known>,
    known: Option<oneshot::Sender<()>>,
    rooms: mpsc::UnboundedSender<Room>,
    open: HashMap<ChannelId, Window>,
}

/// What the door has to remember of one window.
struct Window {
    to: Arc<ChannelWriteHalf<client::Msg>>,
    answers: mpsc::UnboundedReceiver<bool>,
    writing: Writing,
    /// What kind of terminal, how wide and how high.
    terminal: Option<(String, u32, u32)>,
}

impl Window {
    /// sshd answers one question after the other, and so does this.
    async fn answer(&mut self) -> Result<bool> {
        Ok(tokio::time::timeout(PATIENCE, self.answers.recv()).await.context("sshd doesn't answer")?.unwrap_or(false))
    }
    fn started(&self) -> bool {
        self.writing.lock().is_some()
    }
}

impl Door {
    fn is_them(&self, user: &str, key: &PublicKey) -> bool {
        user == self.who.level && key.key_data() == self.key.key_data()
    }

    fn window(&mut self, id: ChannelId) -> Result<&mut Window> {
        self.open.get_mut(&id).context("there is no such window")
    }

    /// Passes on something that needs an answer. Not after the start: then the person's answer would have to wait behind
    /// their own output.
    async fn pass(&mut self, id: ChannelId, session: &mut Session, m: ChannelMsg) -> Result<bool> {
        let w = self.window(id)?;
        let done = if w.started() {
            false
        } else {
            send(&w.to, m).await?;
            w.answer().await?
        };
        if done { session.channel_success(id) } else { session.channel_failure(id) }?;
        Ok(done)
    }

    /// From here on something can happen, so from here on it is recorded. Without that it doesn't start.
    async fn start(&mut self, id: ChannelId, session: &mut Session, command: String, m: ChannelMsg) -> Result<()> {
        let (shelf, access, resource, who) = (self.shelf.clone(), self.access, self.resource.clone(), self.who.clone());
        let w = self.window(id)?;
        if w.started() {
            return Ok(session.channel_failure(id)?);
        }
        let files = matches!(m, ChannelMsg::RequestSubsystem { .. });
        let kind = if files {
            Kind::Files
        } else if w.terminal.is_some() {
            Kind::Terminal
        } else {
            Kind::Command
        };
        let (term, cols, rows) = w.terminal.clone().unwrap_or((String::new(), 100, 30));
        match shelf.begin(access, &resource, &who, About { kind, command, term, cols, rows }) {
            Ok(tape) => *w.writing.lock() = Some(Paper { tape, sftp: files.then(Sftp::default) }),
            Err(e) => {
                tracing::error!("access {access}: {e:#}");
                // Like a command that says what is wrong. After a plain no, ssh leaves without showing the reason.
                session.channel_success(id)?;
                session.extended_data(id, 1, "pintu can't write the recording, so nothing was started.\r\n".as_bytes().to_vec())?;
                session.exit_status_request(id, 1)?;
                session.eof(id)?;
                return Ok(session.close(id)?);
            }
        }
        send(&w.to, m).await?;
        let done = w.answer().await?;
        Ok(if done { session.channel_success(id) } else { session.channel_failure(id) }?)
    }
}

async fn send(to: &ChannelWriteHalf<client::Msg>, m: ChannelMsg) -> Result<()> {
    match m {
        ChannelMsg::RequestPty { term, col_width, row_height, pix_width, pix_height, terminal_modes, .. } => to.request_pty(true, &term, col_width, row_height, pix_width, pix_height, &terminal_modes).await?,
        ChannelMsg::SetEnv { variable_name, variable_value, .. } => to.set_env(true, variable_name, variable_value).await?,
        ChannelMsg::RequestShell { .. } => to.request_shell(true).await?,
        ChannelMsg::Exec { command, .. } => to.exec(true, command).await?,
        ChannelMsg::RequestSubsystem { name, .. } => to.request_subsystem(true, name).await?,
        _ => bail!("nothing that is passed on"),
    }
    Ok(())
}

/// Forwarding of ports, sockets, X11 and keys isn't here, and russh refuses what isn't here. The certificate doesn't allow
/// it either.
impl server::Handler for Door {
    type Error = anyhow::Error;

    async fn authentication_banner(&mut self) -> Result<Option<String>> {
        Ok(Some(format!("What you do on {} is recorded.\r\n", self.resource)))
    }

    async fn auth_publickey_offered(&mut self, user: &str, offer: PublicKeyOffer<'_>) -> Result<Auth> {
        Ok(if self.is_them(user, offer.public_key) { Auth::Accept } else { Auth::reject() })
    }

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth> {
        Ok(if self.is_them(user, key.public_key) { Auth::Accept } else { Auth::reject() })
    }

    async fn auth_openssh_certificate(&mut self, _: &str, _: &Certificate) -> Result<Auth> {
        Ok(Auth::reject())
    }

    async fn auth_succeeded(&mut self, _: &mut Session) -> Result<()> {
        if let Some(known) = self.known.take() {
            let _ = known.send(());
        }
        Ok(())
    }

    async fn channel_open_session(&mut self, channel: Channel<server::Msg>, reply: ChannelOpenHandle, session: &mut Session) -> Result<()> {
        let there = match tokio::time::timeout(PATIENCE, self.ssh.channel_open_session()).await {
            Ok(Ok(c)) => c,
            _ => {
                reply.reject(ChannelOpenFailure::ConnectFailed).await;
                return Ok(());
            }
        };
        let id = channel.id();
        let (from, to) = there.split();
        let (person, back) = channel.split();
        let (answer, answers) = mpsc::unbounded_channel();
        let (to, writing) = (Arc::new(to), Writing::default());
        self.open.insert(id, Window { to: to.clone(), answers, writing: writing.clone(), terminal: None });
        reply.accept().await;
        let _ = self.rooms.send(Room { person, to, from, back, answer, writing, session: session.handle() });
        Ok(())
    }

    async fn channel_close(&mut self, id: ChannelId, _: &mut Session) -> Result<()> {
        self.open.remove(&id);
        Ok(())
    }

    async fn pty_request(&mut self, id: ChannelId, term: &str, col_width: u32, row_height: u32, pix_width: u32, pix_height: u32, modes: &[(Pty, u32)], session: &mut Session) -> Result<()> {
        let asked = ChannelMsg::RequestPty { want_reply: true, term: term.into(), col_width, row_height, pix_width, pix_height, terminal_modes: modes.to_vec() };
        // Only when sshd agrees. Without a terminal nothing is echoed, so then what comes in is kept too.
        if self.pass(id, session, asked).await? {
            self.window(id)?.terminal = Some((term.chars().filter(|c| !c.is_control()).take(100).collect(), col_width, row_height));
        }
        Ok(())
    }

    async fn env_request(&mut self, id: ChannelId, name: &str, value: &str, session: &mut Session) -> Result<()> {
        self.pass(id, session, ChannelMsg::SetEnv { want_reply: true, variable_name: name.into(), variable_value: value.into() }).await.map(drop)
    }

    async fn shell_request(&mut self, id: ChannelId, session: &mut Session) -> Result<()> {
        self.start(id, session, String::new(), ChannelMsg::RequestShell { want_reply: true }).await
    }

    async fn exec_request(&mut self, id: ChannelId, data: &[u8], session: &mut Session) -> Result<()> {
        self.start(id, session, String::from_utf8_lossy(data).into(), ChannelMsg::Exec { want_reply: true, command: data.to_vec() }).await
    }

    async fn subsystem_request(&mut self, id: ChannelId, name: &str, session: &mut Session) -> Result<()> {
        // Nobody could read a recording of another one.
        if name != "sftp" {
            return Ok(session.channel_failure(id)?);
        }
        self.start(id, session, name.into(), ChannelMsg::RequestSubsystem { want_reply: true, name: name.into() }).await
    }

    async fn window_change_request(&mut self, id: ChannelId, cols: u32, rows: u32, pix_width: u32, pix_height: u32, _: &mut Session) -> Result<()> {
        let w = self.window(id)?;
        if let Some(p) = &mut *w.writing.lock() {
            p.tape.resized(cols, rows)?;
        }
        Ok(w.to.window_change(cols, rows, pix_width, pix_height).await?)
    }

    async fn signal(&mut self, id: ChannelId, signal: Sig, _: &mut Session) -> Result<()> {
        Ok(self.window(id)?.to.signal(signal).await?)
    }
}

/// Both ends of one window.
struct Room {
    person: ChannelReadHalf,
    to: Arc<ChannelWriteHalf<client::Msg>>,
    from: ChannelReadHalf,
    back: ChannelWriteHalf<server::Msg>,
    answer: mpsc::UnboundedSender<bool>,
    writing: Writing,
    session: server::Handle,
}

impl Room {
    async fn carry(self) -> Result<()> {
        let Room { mut person, to, mut from, back, answer, writing, session } = self;
        let id = back.id();
        // Always written down first, and only then passed on.
        let inward = async {
            while let Some(m) = person.wait().await {
                match m {
                    ChannelMsg::Data { data } => {
                        // Nothing runs yet, so there is nobody to give it to.
                        let Some(kept) = writing.lock().as_mut().map(|p| p.sent(&data)) else { continue };
                        kept?;
                        if to.data_bytes(data).await.is_err() {
                            break;
                        }
                    }
                    ChannelMsg::Eof => drop(to.eof().await),
                    ChannelMsg::Close => break,
                    // The door has already seen the rest.
                    _ => {}
                }
            }
            anyhow::Ok(())
        };
        let outward = async {
            while let Some(m) = from.wait().await {
                let write = |from: Side, data: &[u8]| writing.lock().as_mut().map_or(Ok(()), |p| p.shown(from, data));
                let sent = match m {
                    ChannelMsg::Success => answer.send(true).is_ok(),
                    ChannelMsg::Failure => answer.send(false).is_ok(),
                    ChannelMsg::Data { data } => {
                        write(Side::Out, &data)?;
                        back.data_bytes(data).await.is_ok()
                    }
                    ChannelMsg::ExtendedData { data, ext } => {
                        write(Side::Err, &data)?;
                        back.extended_data_bytes(ext, data).await.is_ok()
                    }
                    ChannelMsg::ExitStatus { exit_status } => {
                        if let Some(p) = &mut *writing.lock() {
                            p.tape.exited(exit_status.to_string());
                        }
                        session.exit_status_request(id, exit_status).await.is_ok()
                    }
                    ChannelMsg::ExitSignal { signal_name, core_dumped, error_message, lang_tag } => session.exit_signal_request(id, signal_name, core_dumped, error_message, lang_tag).await.is_ok(),
                    ChannelMsg::Eof => back.eof().await.is_ok(),
                    ChannelMsg::Close => false,
                    _ => true,
                };
                if !sent {
                    break;
                }
            }
            anyhow::Ok(())
        };
        let done = tokio::select! { d = inward => d, d = outward => d };
        // Closes the recording too, now and not when the last one lets go of it.
        writing.lock().take();
        done?;
        let _ = (to.close().await, back.close().await);
        Ok(())
    }
}
