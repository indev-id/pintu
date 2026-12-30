use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub site_name: String,
    /// Where people open pintu. Used in links.
    pub base_url: String,
    pub require_2fa: bool,
    /// May people connect an AI assistant with a personal token?
    pub assistants: bool,
    /// May the managers of a workspace invite people who aren't in pintu yet?
    pub managers_invite: bool,
    /// For how many days. 0: until someone removes the server or its agent.
    pub keep_recordings: i64,
    pub slack_token: String,
    pub slack_channel: String,
    pub slack_signing: String,
    /// With this, pintu calls Slack for /pintu, so Slack doesn't have to reach pintu.
    pub slack_app_token: String,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_user: String,
    pub smtp_pass: String,
    pub smtp_from: String,
    /// "starttls", "tls" or "none"
    pub smtp_security: String,
    pub webhook_url: String,
    pub webhook_secret: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            site_name: "pintu".into(),
            base_url: String::new(),
            require_2fa: true,
            assistants: true,
            managers_invite: true,
            keep_recordings: 90,
            slack_token: String::new(),
            slack_channel: String::new(),
            slack_signing: String::new(),
            slack_app_token: String::new(),
            smtp_host: String::new(),
            smtp_port: 587,
            smtp_user: String::new(),
            smtp_pass: String::new(),
            smtp_from: String::new(),
            smtp_security: "starttls".into(),
            webhook_url: String::new(),
            webhook_secret: String::new(),
        }
    }
}

impl Settings {
    /// Is there a way to get a code to someone?
    pub fn can_send(&self) -> bool {
        !self.slack_token.is_empty() || !self.smtp_host.is_empty()
    }
    /// Never sent to a browser, and encrypted in the database.
    pub fn secrets(&mut self) -> [(&'static str, &mut String); 5] {
        [("slack_token", &mut self.slack_token), ("slack_signing", &mut self.slack_signing), ("slack_app_token", &mut self.slack_app_token), ("smtp_pass", &mut self.smtp_pass), ("webhook_secret", &mut self.webhook_secret)]
    }
}

/// An address that pintu puts in links, and in the installer that people run in a shell. So nothing but what an address needs.
pub fn plain_url(url: &str) -> bool {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or("");
    !rest.is_empty() && rest.len() < 200 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/[]".contains(&b))
}

#[cfg(test)]
mod tests {
    #[test]
    fn addresses_cant_carry_commands() {
        assert!(super::plain_url("https://pintu.example.com/a") && super::plain_url("http://[::1]:3010"));
        for bad in ["https://x$(id)", "https://x`id`", "https://x\"; id", "javascript:alert(1)", "https://", "https://x y"] {
            assert!(!super::plain_url(bad), "{bad}");
        }
    }
}
