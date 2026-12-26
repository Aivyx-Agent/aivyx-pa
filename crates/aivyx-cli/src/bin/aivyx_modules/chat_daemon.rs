//! `aivyx-pa --channel <app>` with a daemon running: this process only talks
//! to the chat app and hands every message to the daemon. It never opens the
//! store (the daemon holds its lock), so it runs before `run` would.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use aivyx_channel::ChannelKind;
use aivyx_channel::daemon_client::{self, DaemonSession};
use aivyx_channel::daemon_ipc::FrontendType;
use aivyx_channel::daemon_server::DaemonError;
use aivyx_config::AivyxConfig;
use aivyx_core::CancellationToken;
use aivyx_matrix::credentials::MatrixKeys;
use secrecy::ExposeSecret;

fn frontend_of(kind: ChannelKind) -> Option<FrontendType> {
    match kind {
        ChannelKind::Telegram => Some(FrontendType::Telegram),
        ChannelKind::Discord => Some(FrontendType::Discord),
        ChannelKind::Slack => Some(FrontendType::Slack),
        ChannelKind::Matrix => Some(FrontendType::Matrix),
        ChannelKind::Proton => Some(FrontendType::Proton),
        ChannelKind::Signal => Some(FrontendType::Signal),
        ChannelKind::Local | ChannelKind::Voice => None,
    }
}

/// The running daemon's socket when `kind` is a chat app; `None` means this
/// process answers by itself.
pub async fn socket(kind: ChannelKind) -> Option<PathBuf> {
    frontend_of(kind)?;
    let socket = super::default_socket_path().ok()?;
    daemon_client::daemon_is_running(&socket).await.then_some(socket)
}

/// Runs the chat app until Ctrl-C. `matrix_keys` is needed for Matrix only.
pub async fn run(
    kind: ChannelKind,
    config: &AivyxConfig,
    matrix_keys: Option<&MatrixKeys>,
    socket: &Path,
) -> Result<(), String> {
    let frontend = frontend_of(kind).ok_or("not a chat app")?;
    let role = Some(config.active_role.value.clone());
    // A role the daemon refuses would fail every message; say so now.
    match DaemonSession::connect(socket, role.clone(), Some(frontend)).await {
        Ok(session) => {
            let _ = session.disconnect().await;
        }
        Err(DaemonError::Locked(message)) => eprintln!("aivyx-pa: {message}"),
        Err(e) => return Err(format!("the daemon at {} refused the session: {e}", socket.display())),
    }

    let shutdown = CancellationToken::new();
    let stop = shutdown.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_err() {
            super::exit_signals::exit(130);
        }
        eprintln!("\naivyx-pa: stopping once the current message is answered.");
        stop.cancel();
    });
    let live = |what: String| {
        eprintln!(
            "aivyx-pa {} — {what}\ndaemon: {}",
            env!("CARGO_PKG_VERSION"),
            socket.display()
        );
    };
    let socket_path = socket.to_path_buf();
    let instance = || aivyx_instance::InstancePaths::current().map_err(|e| e.to_string());

    let result = match kind {
        ChannelKind::Telegram => {
            let tg = config.telegram.as_ref().ok_or("no [telegram] section in your config")?;
            let token = tg.token.as_ref().ok_or("no Telegram token is set")?;
            let transport = aivyx_telegram::transport::ReqwestTransport::new(token.value.expose_secret());
            let chat = tg.chat_filter.as_ref().map(|c| c.value);
            live(match chat {
                Some(id) => format!("Telegram bot live, answering chat {id}"),
                None => "Telegram bot live, answering any chat (as a stranger: no `chat_id` is set)".into(),
            });
            aivyx_channel::telegram_daemon_frontend::run_telegram_daemon_multi_session(
                Arc::new(transport),
                chat,
                socket_path,
                role,
                shutdown,
                tg.team_run_channel,
                tg.team_trigger_rate_limit,
                tg.team_command_allowed_senders.clone(),
            )
            .await
        }
        ChannelKind::Discord => {
            let dc = config.discord.as_ref().ok_or("no [discord] section in your config")?;
            let token = dc.token.as_ref().ok_or("no Discord token is set")?;
            let transport =
                aivyx_discord::transport::TwilightTransport::new(token.value.expose_secret());
            live("Discord bot live".into());
            aivyx_channel::discord_daemon_frontend::run_discord_daemon_multi_session(
                Arc::new(transport),
                dc.channel_filter.as_ref().map(|c| c.value),
                socket_path,
                role,
                shutdown,
                dc.team_run_channel,
                dc.team_trigger_rate_limit,
                dc.team_command_allowed_senders.clone(),
            )
            .await
        }
        ChannelKind::Slack => {
            let sc = config.slack.as_ref().ok_or("no [slack] section in your config")?;
            let bot = sc.bot_token.as_ref().ok_or("no Slack bot token is set")?;
            let app = sc.app_token.as_ref().ok_or("no Slack app token is set")?;
            let transport = aivyx_slack::transport::SlackMorphismTransport::connect(
                bot.value.expose_secret(),
                app.value.expose_secret(),
            )
            .await
            .map_err(|e| format!("connecting to Slack failed: {e}"))?;
            live("Slack bot live".into());
            aivyx_channel::slack_daemon_frontend::run_slack_daemon_multi_session(
                Arc::new(transport),
                sc.channel_filter.as_ref().map(|c| c.value.clone()),
                sc.team_id.as_ref().map(|t| t.value.clone()),
                socket_path,
                role,
                shutdown,
                sc.team_run_channel,
                sc.team_trigger_rate_limit,
                sc.team_command_allowed_senders.clone(),
            )
            .await
        }
        ChannelKind::Matrix => {
            let keys = matrix_keys.ok_or("the Matrix channel needs the store's passphrase")?;
            let mc = config.matrix.as_ref().ok_or(NO_MATRIX)?;
            let (transport, policy, session) = matrix_parts(mc, keys).await?;
            live(format!("Matrix live in {} as {}", mc.room_filter, session.user_id));
            aivyx_channel::matrix_daemon_frontend::run_matrix_daemon_session(
                transport,
                policy,
                socket_path,
                role,
                shutdown,
                mc.team_run_channel,
                mc.team_trigger_rate_limit,
                mc.team_command_allowed_senders.clone(),
            )
            .await
        }
        ChannelKind::Signal => {
            let sc = config.signal.as_ref().ok_or(NO_SIGNAL)?;
            let instance = instance()?;
            let state_dir = instance.signal_dir().ok_or("can't resolve the instance's data folder")?;
            let signal_socket = aivyx_signal::toolconf::socket_path(&instance)
                .ok_or("can't resolve the instance's folders (is HOME set?)")?;
            let transport = aivyx_signal::transport::CliTransport::new(signal_socket);
            let policy = aivyx_signal::policy::SignalPolicy::new(&sc.allowed_senders);
            live(format!("answering Signal messages to {}", sc.account));
            aivyx_channel::signal_daemon_frontend::run_signal_daemon_session(
                &transport,
                &policy,
                &state_dir,
                socket_path,
                role,
                shutdown,
                sc.team_run_channel,
                sc.team_trigger_rate_limit,
                sc.team_command_allowed_senders.clone(),
            )
            .await
        }
        ChannelKind::Proton => {
            let pc = config.proton.as_ref().ok_or(NO_PROTON)?;
            let (transport, policy, state_dir, address) = proton_parts(pc)?;
            live(format!("answering email to {address}"));
            aivyx_channel::proton_daemon_frontend::run_proton_daemon_session(
                &transport,
                &policy,
                &state_dir,
                socket_path,
                role,
                shutdown,
                pc.team_run_channel,
                pc.team_trigger_rate_limit,
                pc.team_command_allowed_senders.clone(),
            )
            .await
        }
        ChannelKind::Local | ChannelKind::Voice => return Err("not a chat app".into()),
    };
    result.map_err(|e| e.to_string())
}

pub const NO_MATRIX: &str = "`--channel matrix` needs a [matrix] section in your config";
pub const NO_SIGNAL: &str = "`--channel signal` needs a [signal] section in your config";
pub const NO_PROTON: &str = "`--channel proton` needs a [proton] section in your config";

/// The Matrix client, policy and session, with or without the daemon.
pub async fn matrix_parts(
    mc: &aivyx_config::MatrixConfig,
    keys: &MatrixKeys,
) -> Result<
    (
        Arc<aivyx_matrix::sdk::SdkTransport>,
        aivyx_matrix::policy::MatrixPolicy,
        aivyx_matrix::credentials::Session,
    ),
    String,
> {
    let dir = aivyx_instance::InstancePaths::current()
        .map_err(|e| e.to_string())?
        .matrix_dir()
        .ok_or("can't resolve the instance's data folder")?;
    let session = aivyx_matrix::credentials::load(keys, &dir)?
        .ok_or("not connected to Matrix yet — run `aivyx-pa connect matrix` first")?;
    let policy = aivyx_matrix::policy::MatrixPolicy {
        room_filter: mc.room_filter.clone(),
        allowed_senders: mc.allowed_senders.clone(),
    };
    let transport =
        aivyx_matrix::sdk::SdkTransport::connect(&session, &dir, &keys.store_passphrase()).await?;
    Ok((transport, policy, session))
}

/// The Bridge connection, policy, state folder and the assistant's address,
/// with or without the daemon.
pub fn proton_parts(
    pc: &aivyx_config::ProtonConfig,
) -> Result<
    (
        aivyx_proton::bridge::BridgeTransport,
        aivyx_proton::policy::ProtonPolicy,
        PathBuf,
        String,
    ),
    String,
> {
    let address = pc.channel_address.clone().ok_or(
        "`--channel proton` needs `channel_address` in [proton] — the address the assistant answers on",
    )?;
    let instance = aivyx_instance::InstancePaths::current().map_err(|e| e.to_string())?;
    let state_dir = instance.proton_dir().ok_or("can't resolve the instance's data folder")?;
    let creds_path = aivyx_proton::credentials::path_for(&instance)
        .ok_or("can't resolve the instance's folders (is HOME set?)")?;
    let creds = aivyx_proton::credentials::load(&creds_path)?
        .ok_or("not connected to Proton Mail Bridge yet — run `aivyx-pa connect proton` first")?;
    if creds.imap_addr != pc.imap_addr || creds.smtp_addr != pc.smtp_addr {
        return Err(
            "[proton] imap_addr / smtp_addr changed since `aivyx-pa connect proton` — run it again"
                .into(),
        );
    }
    let policy = aivyx_proton::policy::ProtonPolicy::new(
        &address,
        &pc.own_addresses,
        &pc.allowed_external_senders,
    );
    Ok((creds.transport(&pc.folder)?, policy, state_dir, address))
}
