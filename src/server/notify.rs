//! Tell people. Codes only ever go to one person: by Slack in a direct message, by email to their own address.

use super::mail::{self, WHERE};
use super::rules::People;
use super::settings::Settings;
use super::{crypto, App, AppState};
use anyhow::{Context, Result};
use futures_util::StreamExt;
use lettre::message::{header::ContentType, Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use serde_json::{json, Value};
use std::time::Duration;

#[derive(Clone, Default, Debug)]
pub struct Message {
    pub user: Option<i64>,
    pub(super) title: String,
    pub(super) text: String,
    pub(super) link: String,
    pub(super) about: Option<About>,
    pub(super) code: Option<Code>,
    /// What to type to use it.
    pub(super) command: String,
    /// For the few mails that are about their link. In all others it comes last, because many can't reach pintu there.
    pub(super) button: String,
    pub(super) after: String,
    /// For the Slack channel and the webhook, where everyone reads along.
    pub(super) shout: String,
}
/// Who gets access to what. An email draws it.
#[derive(Clone, Default, Debug)]
pub struct About {
    /// Number, name and email.
    pub who: (i64, String, String),
    pub resource: String,
    pub brand: String,
    pub facts: Vec<(&'static str, String)>,
}
#[derive(Clone, Default, Debug)]
pub struct Code {
    pub label: String,
    pub digits: String,
    pub valid: String,
    /// Both start with a question, and go on with what to do.
    pub yes: String,
    pub no: String,
}

impl Message {
    pub fn to(user: i64, title: impl Into<String>, text: impl Into<String>, link: impl Into<String>) -> Message {
        Message { user: Some(user), title: title.into(), text: text.into(), link: link.into(), ..Default::default() }
    }
    /// For someone who has no account yet.
    pub fn letter(title: impl Into<String>, text: impl Into<String>, link: impl Into<String>, button: &str, after: impl Into<String>) -> Message {
        Message { title: title.into(), text: text.into(), link: link.into(), button: button.into(), after: after.into(), ..Default::default() }
    }
    pub fn shout_only(text: String, link: String) -> Message {
        Message { shout: text, link, ..Default::default() }
    }
    pub fn shout(mut self, text: String) -> Message {
        self.shout = text;
        self
    }
    pub fn about(mut self, about: About) -> Message {
        self.about = Some(about);
        self
    }
    pub fn code(mut self, code: Code) -> Message {
        self.code = Some(code);
        self
    }
    pub fn command(mut self, command: String) -> Message {
        self.command = command;
        self
    }
}

/// For everything that weakens who has to say yes: one admin alone should not be able to do it without the others knowing.
pub fn admins(people: &People, but: i64, title: impl Into<String>, text: impl Into<String>, link: impl Into<String>) -> Vec<Message> {
    let m = Message { title: title.into(), text: format!("{}\nIf that is not right, talk to them and look at the audit log.", text.into()), link: link.into(), ..Default::default() };
    people.admins.iter().filter(|id| **id != but).map(|id| Message { user: Some(*id), ..m.clone() }).collect()
}

/// In the background: nobody waits for a mail server.
pub fn send(app: &AppState, list: Vec<Message>) {
    send_with(app, app.settings(), list);
}
pub fn send_with(app: &AppState, s: Settings, list: Vec<Message>) {
    if list.is_empty() {
        return;
    }
    let app = app.clone();
    tokio::spawn(async move {
        // A few at a time: everyone in a big team should get theirs before the coffee is cold, without a flood.
        futures_util::stream::iter(&list)
            .for_each_concurrent(8, |m| async {
                if let Err(e) = deliver(&app, &s, m).await {
                    tracing::warn!("a message could not be sent: {e:#}");
                }
            })
            .await;
    });
}

/// Slack reads &, < and > as its own, and * _ ~ ` as styling. Without this, a reason could fake a link.
pub fn slack_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").chars().flat_map(|c| if "*_~`".contains(c) { vec!['\u{200b}', c] } else { vec![c] }).collect()
}

async fn deliver(app: &App, s: &Settings, m: &Message) -> Result<()> {
    let link = format!("{}{}", app.base_url(), m.link);
    let mut trouble = vec![];
    if let Some(user) = m.user {
        let email: String = app.db.read(move |c| Ok(c.query_row("SELECT email FROM users WHERE id=? AND removed=0", [user], |r| r.get(0))?)).await.map_err(|e| anyhow::anyhow!("{e}"))?;
        if !s.slack_token.is_empty() {
            let command = if m.command.is_empty() { String::new() } else { format!("\nConnect with `{}`", m.command) };
            let code = m.code.as_ref().map(|c| format!("\n\nCode: *{}*\n{}\n{}\n{}", c.digits, c.valid, slack_text(&c.yes), slack_text(&c.no))).unwrap_or_default();
            let text = format!("*{}*\n{}{command}{code}\n_{WHERE}: <{link}|open pintu>_", slack_text(&m.title), slack_text(&m.text));
            if let Err(e) = slack_dm(app, s, &email, &text).await {
                trouble.push(format!("{e:#}"));
            }
        }
        if !s.smtp_host.is_empty() {
            if let Err(e) = mail(app, s, &email, m).await {
                trouble.push(format!("{e:#}"));
            }
        }
    }
    if !m.shout.is_empty() {
        if !s.slack_token.is_empty() && !s.slack_channel.is_empty() {
            let r = slack(app, &s.slack_token, "chat.postMessage", &json!({ "channel": s.slack_channel, "text": format!("{}\n<{link}|Open pintu>", slack_text(&m.shout)), "unfurl_links": false })).await;
            trouble.extend(r.err().map(|e| format!("{e:#}")));
        }
        if !s.webhook_url.is_empty() {
            trouble.extend(webhook(app, s, &m.shout, &link).await.err().map(|e| format!("{e:#}")));
        }
    }
    anyhow::ensure!(trouble.is_empty(), "{}", trouble.join("; "));
    Ok(())
}

pub async fn slack(app: &App, token: &str, method: &str, body: &Value) -> Result<Value> {
    // Only for the tests, which bring their own Slack.
    let base = std::env::var("PINTU_SLACK_API").unwrap_or_else(|_| "https://slack.com/api".into());
    let form: Vec<(String, String)> = body.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))).collect();
    let r: Value = app.http.post(format!("{base}/{method}")).bearer_auth(token).form(&form).send().await.context("can't reach Slack")?.json().await.context("Slack gave a strange answer")?;
    anyhow::ensure!(r["ok"] == true, "Slack says {} to {method}", r["error"].as_str().unwrap_or("no"));
    Ok(r)
}

async fn slack_dm(app: &App, s: &Settings, email: &str, text: &str) -> Result<()> {
    let u = slack(app, &s.slack_token, "users.lookupByEmail", &json!({ "email": email })).await.with_context(|| format!("no Slack message for {email}"))?;
    slack(app, &s.slack_token, "chat.postMessage", &json!({ "channel": u["user"]["id"], "text": text, "unfurl_links": false })).await?;
    Ok(())
}

type Smtp = AsyncSmtpTransport<Tokio1Executor>;

/// The line to the mail server, kept open for the next message, and the settings that it was made with.
#[derive(Default)]
pub struct Mailer(parking_lot::Mutex<Option<(String, Smtp)>>);

impl Mailer {
    fn get(&self, s: &Settings) -> Result<Smtp> {
        let key = format!("{:?}", (&s.smtp_host, s.smtp_port, &s.smtp_user, &s.smtp_pass, &s.smtp_security));
        let mut kept = self.0.lock();
        if let Some((_, t)) = kept.as_ref().filter(|x| x.0 == key) {
            return Ok(t.clone());
        }
        let mut b = match s.smtp_security.as_str() {
            "tls" => Smtp::relay(&s.smtp_host)?,
            "none" => Smtp::builder_dangerous(&s.smtp_host),
            _ => Smtp::starttls_relay(&s.smtp_host)?,
        }
        .port(s.smtp_port)
        .timeout(Some(Duration::from_secs(15)));
        if !s.smtp_user.is_empty() {
            b = b.credentials(Credentials::new(s.smtp_user.clone(), s.smtp_pass.clone()));
        }
        let t = b.build();
        *kept = Some((key, t.clone()));
        Ok(t)
    }
}

/// One mail with a design, and the same as plain text.
pub async fn mail(app: &App, s: &Settings, to: &str, m: &Message) -> Result<()> {
    let link = format!("{}{}", app.base_url(), m.link);
    let subject = if m.title.contains(&s.site_name) { m.title.clone() } else { format!("[{}] {}", s.site_name, m.title) };
    let subject: String = subject.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let (html, pictures) = mail::html(m, &s.site_name, &link);
    let mut page = MultiPart::related().singlepart(SinglePart::html(html));
    for p in pictures {
        page = page.singlepart(Attachment::new_inline(format!("{}@pintu", p.id)).body(p.png.to_vec(), ContentType::parse("image/png")?));
    }
    let body = MultiPart::alternative().singlepart(SinglePart::plain(mail::plain(m, &link))).multipart(page);
    let mut from: Mailbox = s.smtp_from.parse().context("the sender address is not right")?;
    from.name.get_or_insert_with(|| s.site_name.clone());
    let m = lettre::Message::builder().from(from).to(to.parse()?).subject(subject).multipart(body)?;
    app.mailer.get(s)?.send(m).await.with_context(|| format!("the mail server didn't take the message to {to}"))?;
    Ok(())
}

async fn webhook(app: &App, s: &Settings, text: &str, link: &str) -> Result<()> {
    let at = (pintu_core::now_ms() / 1000).to_string();
    let body = json!({ "text": text, "link": link, "at": at }).to_string();
    let sign = crypto::hmac_hex(&s.webhook_secret, &[at.as_bytes(), b".", body.as_bytes()]);
    let r = app.http.post(&s.webhook_url).header("content-type", "application/json").header("x-pintu-time", at).header("x-pintu-signature", sign).body(body).send().await.context("the webhook doesn't answer")?;
    anyhow::ensure!(r.status().is_success(), "the webhook answered {}", r.status());
    Ok(())
}

/// For the button in the settings: every channel, one after the other, with what went wrong.
pub async fn test(app: &App, email: &str) -> Vec<(&'static str, Option<String>)> {
    let s = &app.settings();
    let mut out = vec![];
    let text = "This is a test from pintu. It works.";
    if !s.slack_token.is_empty() {
        out.push(("Slack", slack_dm(app, s, email, text).await.err().map(|e| format!("{e:#}"))));
        if !s.slack_channel.is_empty() {
            out.push(("Slack channel", slack(app, &s.slack_token, "chat.postMessage", &json!({ "channel": s.slack_channel, "text": text })).await.err().map(|e| format!("{e:#}"))));
        }
    }
    if !s.slack_app_token.is_empty() {
        let r = slack(app, &s.slack_app_token, "apps.connections.open", &json!({})).await;
        out.push(("Slack command /pintu", r.err().map(|e| format!("{e:#}"))));
    }
    if !s.smtp_host.is_empty() {
        out.push(("Email", mail(app, s, email, &Message { title: "Test from pintu".into(), text: text.into(), link: "/".into(), ..Default::default() }).await.err().map(|e| format!("{e:#}"))));
    }
    if !s.webhook_url.is_empty() {
        out.push(("Webhook", webhook(app, s, text, &app.base_url()).await.err().map(|e| format!("{e:#}"))));
    }
    out
}
