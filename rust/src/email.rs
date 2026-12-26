use std::{
    error::Error,
    fs,
    num::NonZeroU32,
    path::PathBuf,
    time::{Duration, Instant},
};

use clap::Args;
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor, message::Mailbox,
    transport::smtp::authentication::Credentials,
};
use tokio::{sync::mpsc, time::timeout};

#[derive(Args)]
pub struct EmailArgs {
    #[arg(
        long,
        env = "QLINKS_ADMINS",
        value_delimiter = ',',
        value_name = "MAILBOX"
    )]
    admin: Vec<Mailbox>,

    #[arg(long, env = "QLINKS_SERVER_EMAIL", default_value = "root@localhost")]
    server_email: String,

    #[arg(
        long,
        env = "QLINKS_EMAIL_THROTTLE",
        default_value = "2,60",
        value_name = "COUNT,SECONDS",
        value_parser = parse_throttle
    )]
    email_throttle: Throttle,

    #[arg(long, env = "QLINKS_EMAIL_HOST")]
    email_host: Option<String>,

    #[arg(long, env = "QLINKS_EMAIL_PORT", requires = "email_host")]
    email_port: Option<u16>,

    #[arg(long, env = "QLINKS_EMAIL_HOST_USER", requires_all = ["email_host", "email_password_file"])]
    email_host_user: Option<String>,

    #[arg(long, env = "QLINKS_EMAIL_PASSWORD_FILE", requires = "email_host_user")]
    email_password_file: Option<PathBuf>,
}

fn parse_throttle(value: &str) -> Result<Throttle, String> {
    let invalid = "expected COUNT,SECONDS with two positive integers";
    let (limit, seconds) = value.split_once(',').ok_or(invalid)?;
    let limit = limit.parse().map_err(|_| invalid)?;
    let seconds: NonZeroU32 = seconds.parse().map_err(|_| invalid)?;
    Ok(Throttle {
        limit,
        interval: Duration::from_secs(seconds.get().into()),
        start: Instant::now(),
        count: 0,
    })
}

#[derive(Clone)]
struct Throttle {
    limit: NonZeroU32,
    interval: Duration,
    start: Instant,
    count: u32,
}

impl Throttle {
    fn allow(&mut self, now: Instant) -> bool {
        if self.count == 0 || now.duration_since(self.start) >= self.interval {
            self.start = now;
            self.count = 0;
        }
        if self.count >= self.limit.get() {
            return false;
        }
        self.count += 1;
        true
    }
}

impl EmailArgs {
    fn transport(&self) -> Result<AsyncSmtpTransport<Tokio1Executor>, Box<dyn Error>> {
        let Some(host) = &self.email_host else {
            return Ok(AsyncSmtpTransport::unencrypted_localhost());
        };

        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::relay(host)?;
        if let Some(port) = self.email_port {
            builder = builder.port(port);
        }
        if let (Some(user), Some(path)) = (&self.email_host_user, &self.email_password_file) {
            let password = fs::read_to_string(path)?;
            let password = password.trim();
            if password.is_empty() {
                return Err("SMTP password file is empty".into());
            }
            builder = builder.credentials(Credentials::new(user.clone(), password.to_owned()));
        }

        Ok(builder.build())
    }

    pub fn start(self) -> Result<Option<mpsc::Sender<String>>, Box<dyn Error>> {
        if self.admin.is_empty() {
            return Ok(None);
        }

        let smtp = self.transport()?;
        let host = hostname::get()?.to_string_lossy().into_owned();
        let sender: Mailbox = self.server_email.replace("{hostname}", &host).parse()?;
        let mut message = Message::builder()
            .from(sender)
            .subject(format!("[QLinks] Edge error on {host}"));
        for admin in self.admin {
            message = message.to(admin);
        }

        let mut throttle = self.email_throttle;
        let (tx, mut rx) = mpsc::channel::<String>(16);
        tokio::spawn(async move {
            while let Some(reason) = rx.recv().await {
                if !throttle.allow(Instant::now()) {
                    continue;
                }

                let body = format!("QLinks edge: {host}\nHTTP 503 Service Unavailable\n{reason}\n");
                if let Err(err) = deliver(&smtp, message.clone(), body).await {
                    tracing::error!(%err, "could not send admin email");
                }
            }
        });
        Ok(Some(tx))
    }
}

async fn deliver(
    smtp: &AsyncSmtpTransport<Tokio1Executor>,
    message: lettre::message::MessageBuilder,
    body: String,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mail = message.body(body)?;
    timeout(Duration::from_secs(5), smtp.send(mail)).await??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttle_window_starts_with_first_error() {
        let mut throttle = parse_throttle("1,60").unwrap();
        let first = Instant::now() + Duration::from_secs(30);
        assert!(throttle.allow(first));
        assert!(!throttle.allow(first + Duration::from_secs(59)));
        assert!(throttle.allow(first + Duration::from_secs(60)));
    }

    #[test]
    fn invalid_throttle() {
        for value in ["0,60", "1,0", "1", "1,2,3"] {
            assert!(parse_throttle(value).is_err());
        }
    }
}
