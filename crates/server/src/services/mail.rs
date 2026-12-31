//! `backend/src/utils/mail.ts`: the two mails this app sends, each with a link
//! that works once.

use std::time::Duration;

use lettre::message::{Mailbox, header::ContentType};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};

use crate::db::uuid_v4;

/// Somebody waits for the answer, so a mail server that says nothing is given up
/// after the time Node gave it. `lettre` limits only the connecting.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);
const DEFAULT_PORT: u16 = 587;
/// Encrypted from the first byte. On any other port TLS starts when the server
/// offers it.
const TLS_PORT: u16 = 465;
const DEFAULT_FROM: &str = "BrightBoost <noreply@brightboost.app>";

/// `SMTP_*` and `MAIL_FROM`.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub user: Option<String>,
    pub password: Option<String>,
    pub from: Option<String>,
}

type Transport = AsyncSmtpTransport<Tokio1Executor>;

#[derive(Debug)]
pub struct Mailer {
    server: Option<Transport>,
    from: String,
    /// Outside production a mail that cannot be sent is shown in the terminal,
    /// where whoever develops takes the link from.
    show: bool,
}

impl Mailer {
    pub fn new(settings: &Settings, production: bool) -> Result<Self, String> {
        let server = settings.host.as_deref().map(|host| connect(host, settings));
        Ok(Self {
            server: server.transpose().map_err(|e| format!("SMTP_HOST: {e}"))?,
            from: settings
                .from
                .clone()
                .unwrap_or_else(|| DEFAULT_FROM.to_owned()),
            show: !production,
        })
    }

    /// Whether somebody can read it now.
    async fn send(&self, to: &str, subject: &str, html: String) -> bool {
        match self.deliver(to, subject, html.clone()).await {
            Ok(()) => true,
            Err(reason) if self.show => {
                println!("[MAIL] not sent: {reason}\n  Subject: {subject}\n{html}");
                true
            }
            Err(reason) => {
                eprintln!("[MAIL] not sent: {reason}");
                false
            }
        }
    }

    async fn deliver(&self, to: &str, subject: &str, html: String) -> Result<(), String> {
        let server = self.server.as_ref().ok_or("SMTP_HOST is not set")?;
        // Neither error may quote the address.
        let mailbox = |text: &str, whose: &str| {
            let parsed = text.parse::<Mailbox>();
            parsed.map_err(|_| format!("{whose} is not an address"))
        };
        let from = mailbox(&self.from, "MAIL_FROM")?;
        // Mail without an id of its sender's domain looks like spam.
        let id = format!("<{}@{}>", uuid_v4(), from.email.domain());
        let message = Message::builder()
            .message_id(Some(id))
            .from(from)
            .to(mailbox(to, "the recipient")?)
            .subject(subject)
            .header(ContentType::TEXT_HTML)
            .body(html)
            .map_err(|e| e.to_string())?;
        let sent = tokio::time::timeout(ANSWER_WITHIN, server.send(message)).await;
        match sent.map_err(|_| "the mail server does not answer")? {
            Ok(_) => Ok(()),
            // A server's own words may quote the address.
            Err(error) => Err(match error.status() {
                Some(code) => format!("the mail server answered {code}"),
                None => error.to_string(),
            }),
        }
    }

    /// Works for an hour. Whether it arrived is not for the one who asks to know.
    pub async fn password_reset(&self, to: &str, link: &str) {
        let html = page(&RESET.replace("{link}", link));
        self.send(to, "BrightBoost — Password Reset Request", html)
            .await;
    }

    /// Invites an adult to set up a child's sign-in at home (#872).
    pub async fn home_access_invite(&self, to: &str, link: &str, child: &str) -> bool {
        let child = child.replace(['<', '>', '&', '"', '\''], "");
        let html = INVITE.replace("{link}", link).replace("{child}", &child);
        self.send(to, "BrightBoost — Set up home access", page(&html))
            .await
    }
}

fn connect(host: &str, settings: &Settings) -> Result<Transport, lettre::transport::smtp::Error> {
    let port = settings.port.unwrap_or(DEFAULT_PORT);
    let tls = TlsParameters::new(host.to_owned())?;
    let mut server = Transport::builder_dangerous(host)
        .port(port)
        .timeout(Some(ANSWER_WITHIN))
        .tls(if port == TLS_PORT {
            Tls::Wrapper(tls)
        } else {
            Tls::Opportunistic(tls)
        });
    if let (Some(user), Some(password)) = (&settings.user, &settings.password) {
        server = server.credentials(Credentials::new(user.clone(), password.clone()));
    }
    Ok(server.build())
}

/// What both mails begin and end with.
fn page(content: &str) -> String {
    format!("{HEAD}{content}{FOOT}")
}

const HEAD: &str = r#"<div style="font-family: Arial, Helvetica, sans-serif; max-width: 480px; margin: 0 auto; padding: 24px; color: #1e293b;">
        <div style="text-align: center; margin-bottom: 24px;">
          <h1 style="font-size: 22px; color: #1e40af; margin: 0;">BrightBoost</h1>
          <p style="font-size: 13px; color: #64748b; margin: 4px 0 0;">K-8 STEM Learning Platform</p>
        </div>
        <p style="font-size: 15px; line-height: 1.6;">Hi,</p>
        <p style="font-size: 15px; line-height: 1.6;">
"#;
const FOOT: &str = r#"        <hr style="border: none; border-top: 1px solid #e2e8f0; margin: 24px 0;" />
        <p style="font-size: 12px; color: #94a3b8; text-align: center;">
          BrightBoost &mdash; Bright Bots Initiative<br />
          This is an automated message. Please do not reply.
        </p>
      </div>"#;
const RESET: &str = r#"          We received a request to reset your BrightBoost password.
          Click the button below to choose a new password:
        </p>
        <div style="text-align: center; margin: 28px 0;">
          <a href="{link}"
             style="display: inline-block; padding: 12px 32px; background-color: #1e40af; color: #ffffff; font-weight: bold; font-size: 15px; text-decoration: none; border-radius: 8px;">
            Reset Password
          </a>
        </div>
        <p style="font-size: 13px; color: #64748b; line-height: 1.5;">
          This link expires in 1 hour. If you didn't request a password reset,
          you can safely ignore this email — your password will not change.
        </p>
"#;
const INVITE: &str = r#"          {child}'s teacher invited you to set up a home login so {child} can
          keep learning at home. Choose the email and password you will use to sign in:
        </p>
        <div style="text-align: center; margin: 28px 0;">
          <a href="{link}"
             style="display: inline-block; padding: 12px 32px; background-color: #1e40af; color: #ffffff; font-weight: bold; font-size: 15px; text-decoration: none; border-radius: 8px;">
            Set Up Home Access
          </a>
        </div>
        <p style="font-size: 13px; color: #64748b; line-height: 1.5;">
          This link works once and expires in 72 hours. If you were not expecting it,
          you can ignore this email — nothing changes on the account.
        </p>
"#;

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
    use tokio::net::TcpListener;

    use super::{INVITE, Mailer, RESET, Settings, page};

    /// The file of the Node server, from one `html: \`` to its `\`.trim()`.
    fn nodes_pages() -> Vec<String> {
        let source = include_str!("../../tests/golden/node/mail.ts");
        let pages = source.split("html: `").skip(1);
        let page = |text: &str| {
            text.split("`.trim()")
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        pages.map(page).collect()
    }

    #[test]
    fn both_mails_say_what_nodes_say() {
        let [invite, reset] = &nodes_pages()[..] else {
            panic!("mail.ts has two mails");
        };
        assert_eq!(page(RESET), reset.replace("${resetUrl}", "{link}"));
        let invite = invite.replace("${acceptUrl}", "{link}");
        assert_eq!(page(INVITE), invite.replace("${safeName}", "{child}"));
    }

    /// Takes one mail as a server would that asks for a login. Returns all that was said to it.
    async fn taken(listener: TcpListener) -> String {
        let (client, _) = listener.accept().await.expect("a client");
        let mut client = BufReader::new(client);
        let (mut said, mut is_text) = (String::new(), false);
        let mut answer = "220 test\r\n";
        loop {
            client.write_all(answer.as_bytes()).await.expect("sent");
            let from = said.len();
            assert_ne!(client.read_line(&mut said).await.expect("a line"), 0);
            let line = &said[from..];
            answer = match line.trim_end().split(' ').next().unwrap_or_default() {
                "." => {
                    client.write_all(b"250 ok\r\n").await.expect("sent");
                    return said;
                }
                _ if is_text => "",
                "EHLO" => "250-test\r\n250 AUTH PLAIN\r\n",
                "AUTH" => "235 ok\r\n",
                "DATA" => {
                    is_text = true;
                    "354 go on\r\n"
                }
                _ => "250 ok\r\n",
            };
        }
    }

    #[tokio::test]
    async fn a_mail_goes_out_with_the_login_and_an_id_of_its_senders_domain() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let settings = Settings {
            host: Some("127.0.0.1".to_owned()),
            port: listener.local_addr().ok().map(|address| address.port()),
            user: Some("school".to_owned()),
            password: Some("pass".to_owned()),
            from: Some("School <school@example.org>".to_owned()),
        };
        let mailer = Mailer::new(&settings, true).expect("an address");
        let send = mailer.home_access_invite("adult@example.org", "https://example.org/", "Ada");
        let (sent, said) = tokio::join!(send, taken(listener));
        assert!(sent, "{said}");
        // printf '\0school\0pass' | base64
        assert!(said.contains("AUTH PLAIN AHNjaG9vbABwYXNz\r\n"), "{said}");
        let id = said.lines().find(|line| line.starts_with("Message-ID: "));
        assert!(id.is_some_and(|id| id.ends_with("@example.org>")), "{said}");
    }
}
